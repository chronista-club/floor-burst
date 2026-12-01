// Memory: mem_1ChaRYA6npD2rGb3zUmGsi
use std::process::Command;

#[test]
fn independent_commands_expose_the_live_options_and_demo_stays_compatible() {
    for (command, flags) in [
        ("server", vec!["--listen", "--bpm"]),
        (
            "feed",
            vec![
                "--connect",
                "--club",
                "--swap-club",
                "--wav",
                "--bpm",
                "--beats",
                "--loop",
            ],
        ),
        (
            "view",
            vec![
                "--connect",
                "--club",
                "--window",
                "--mute",
                "--latency-ms",
                "--duration-secs",
                "--name",
            ],
        ),
        (
            "demo",
            vec![
                "--bpm",
                "--beats",
                "--club",
                "--swap-club",
                "--window",
                "--snapshot",
                "--record",
            ],
        ),
    ] {
        let result = Command::new(env!("CARGO_BIN_EXE_floor-burst"))
            .args([command, "--help"])
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{command}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        let help = String::from_utf8(result.stdout).unwrap();
        for flag in flags {
            assert!(help.contains(flag), "{command} missing {flag}");
        }
    }
}

#[cfg(unix)]
mod live {
    use floor_burst::macos_audio::MachTimebase;
    use floor_burst::timeline::{Beats, Tempo, TimeUs, Timeline};
    use floor_burst::transport::{BurstServer, BurstViewer};
    use floor_burst::wav::write_s24le_wav;
    use std::process::Stdio;
    use std::time::{Duration, Instant};
    use tokio::io::{AsyncBufReadExt, BufReader};
    use tokio::process::{Child, Command};

    fn command() -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_floor-burst"));
        c.kill_on_drop(true)
            .env("RUST_LOG", "off")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        c
    }
    fn interrupt(child: &Child) {
        assert!(
            std::process::Command::new("/bin/kill")
                .args(["-INT", &child.id().unwrap().to_string()])
                .status()
                .unwrap()
                .success()
        );
    }
    fn timeline() -> Timeline {
        Timeline {
            tempo: Tempo::from_bpm(128.),
            beat_origin: Beats(0),
            time_origin_us: TimeUs(MachTimebase::system().now_micros()),
        }
    }

    #[tokio::test]
    async fn server_process_announces_port_and_shuts_down_on_ctrl_c() {
        let mut child = command()
            .args(["server", "--listen", "127.0.0.1:0"])
            .spawn()
            .unwrap();
        let mut stdout = BufReader::new(child.stdout.take().unwrap()).lines();
        let line = tokio::time::timeout(Duration::from_secs(5), stdout.next_line())
            .await
            .unwrap()
            .unwrap()
            .expect("server startup line");
        assert!(line.contains("listening on 127.0.0.1:"), "{line}");
        interrupt(&child);
        let result = tokio::time::timeout(Duration::from_secs(5), child.wait_with_output())
            .await
            .unwrap()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
    }

    #[tokio::test]
    async fn wav_feed_is_paced_and_loop_is_interruptible() {
        let server = BurstServer::start("127.0.0.1:0", timeline()).await.unwrap();
        let viewer = BurstViewer::join(server.local_addr(), 40_000)
            .await
            .unwrap();
        let path = std::env::temp_dir().join(format!("floor-burst-cli-{}.wav", std::process::id()));
        write_s24le_wav(&path, &vec![1000; 48_000 * 2], 48_000, 2).unwrap();
        let start = Instant::now();
        let child = command()
            .args([
                "feed",
                "--connect",
                &server.local_addr().to_string(),
                "--wav",
            ])
            .arg(&path)
            .spawn()
            .unwrap();
        // All 100 chunks cannot arrive before their lead-time window.
        assert!(
            viewer
                .wait_for_audio_chunks(100, Duration::from_millis(200))
                .await
                .is_err()
        );
        viewer
            .wait_for_audio_chunks(100, Duration::from_secs(5))
            .await
            .expect("paced WAV received");
        let result = tokio::time::timeout(Duration::from_secs(5), child.wait_with_output())
            .await
            .unwrap()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert!(start.elapsed() >= Duration::from_millis(800));
        let mut repeating = command()
            .args([
                "feed",
                "--connect",
                &server.local_addr().to_string(),
                "--beats",
                "1",
                "--bpm",
                "1000",
                "--loop",
            ])
            .spawn()
            .unwrap();
        tokio::time::sleep(Duration::from_millis(400)).await;
        assert!(
            repeating.try_wait().unwrap().is_none(),
            "loop must stay running"
        );
        interrupt(&repeating);
        let result = tokio::time::timeout(Duration::from_secs(5), repeating.wait_with_output())
            .await
            .unwrap()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        std::fs::remove_file(path).unwrap();
        viewer.close().await;
        server.shutdown().await;
    }

    #[tokio::test]
    async fn two_mute_view_processes_exit_after_duration_without_audio_device() {
        let server = BurstServer::start("127.0.0.1:0", timeline()).await.unwrap();
        let addr = server.local_addr().to_string();
        let observer = BurstViewer::join(server.local_addr(), 0).await.unwrap();
        let first = command()
            .args([
                "view",
                "--connect",
                &addr,
                "--mute",
                "--duration-secs",
                "1",
                "--name",
                "cli-mako",
            ])
            .spawn()
            .unwrap();
        let second = command()
            .args([
                "view",
                "--connect",
                &addr,
                "--mute",
                "--duration-secs",
                "1",
                "--name",
                "cli-friend",
            ])
            .spawn()
            .unwrap();
        let club = floor_burst::club::ClubBlueprint::parse_kdl(include_str!(
            "../clubs/underground-floor.kdl"
        ))
        .unwrap();
        tokio::time::timeout(Duration::from_secs(1), async {
            loop {
                let names: Vec<_> = observer
                    .evaluate_current_scene(&club)
                    .divers
                    .into_iter()
                    .map(|d| d.display_name)
                    .collect();
                if names.iter().any(|n| n == "cli-mako") && names.iter().any(|n| n == "cli-friend")
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("CLI --name reaches the shared roster");
        for child in [first, second] {
            let result = tokio::time::timeout(Duration::from_secs(5), child.wait_with_output())
                .await
                .unwrap()
                .unwrap();
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
            let output = String::from_utf8_lossy(&result.stdout);
            assert!(output.contains("mute"), "{output}");
            assert!(output.contains("mako-underground"), "{output}");
        }
        observer.close().await;
        server.shutdown().await;
    }
}
