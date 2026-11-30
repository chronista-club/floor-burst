// Custom Metal Surface Shader Modifier for Floor Grid (`shaders/floor_grid.metal`)
// Driven by CoreAudio playhead_time_us -> beatPhase
#pragma arguments
float beatPhase;
float pulseEnergy;

#pragma body
float2 uv = _surface.diffuseTexcoord * 16.0;
float2 grid = abs(fract(uv - 0.5) - 0.5) / fwidth(uv);
float line = min(grid.x, grid.y);
float gridMask = 1.0 - min(line, 1.0);
float wave = 0.5 + 0.5 * cos(length(_surface.position.xz) * 1.4 - beatPhase * 6.2831853);
float glow = gridMask * (0.45 + 0.85 * (1.0 - beatPhase) * pulseEnergy) + wave * 0.15;
_surface.emission.rgb += _surface.diffuse.rgb * glow;
