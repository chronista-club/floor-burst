//! Rounded regular tetrahedron: pure geometry shared with the native viewer.
//! Memory: mem_1Chabj6D7EXF5maDguFD2U
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct AvatarMesh {
    pub vertices: Vec<[f64; 3]>,
    pub normals: Vec<[f64; 3]>,
    pub indices: Vec<u32>,
}

pub const BEVEL_RADIUS: f64 = 0.075;
pub const INNER_RADIUS: f64 = 0.4;

pub fn rounded_tetrahedron() -> AvatarMesh {
    // An octasphere has the tetrahedral symmetry group as a subgroup. Rotate
    // both it and the inner tetrahedron together to keep one corner at +Y.
    let mut directions = vec![
        [1., 0., 0.],
        [-1., 0., 0.],
        [0., 1., 0.],
        [0., -1., 0.],
        [0., 0., 1.],
        [0., 0., -1.],
    ];
    let mut faces = vec![
        [0, 2, 4],
        [2, 1, 4],
        [1, 3, 4],
        [3, 0, 4],
        [2, 0, 5],
        [1, 2, 5],
        [3, 1, 5],
        [0, 3, 5],
    ];
    for _ in 0..3 {
        let mut midpoints = std::collections::BTreeMap::new();
        let mut refined = Vec::new();
        for [a, b, c] in faces {
            let mut midpoint = |a: u32, b: u32| {
                *midpoints.entry((a.min(b), a.max(b))).or_insert_with(|| {
                    let index = directions.len() as u32;
                    directions.push(normalize(add(
                        directions[a as usize],
                        directions[b as usize],
                    )));
                    index
                })
            };
            let ab = midpoint(a, b);
            let bc = midpoint(b, c);
            let ca = midpoint(c, a);
            refined.extend([[a, ab, ca], [ab, b, bc], [ca, bc, c], [ab, bc, ca]]);
        }
        faces = refined;
    }
    let mut mesh = AvatarMesh::default();
    for direction in directions {
        let q = orient(direction);
        let closest = closest_point_on_tetrahedron(q);
        let normal = normalize(sub(q, closest));
        mesh.vertices
            .push(add(closest, scale(normal, BEVEL_RADIUS)));
        mesh.normals.push(normal);
    }
    mesh.indices = faces.into_iter().flatten().collect();
    mesh
}

type Vec3 = [f64; 3];
fn add(a: Vec3, b: Vec3) -> Vec3 {
    std::array::from_fn(|i| a[i] + b[i])
}
fn sub(a: Vec3, b: Vec3) -> Vec3 {
    std::array::from_fn(|i| a[i] - b[i])
}
fn scale(a: Vec3, t: f64) -> Vec3 {
    a.map(|v| v * t)
}
fn dot(a: Vec3, b: Vec3) -> f64 {
    a.into_iter().zip(b).map(|(a, b)| a * b).sum()
}
fn normalize(a: Vec3) -> Vec3 {
    scale(a, 1. / dot(a, a).sqrt())
}
fn orient(a: Vec3) -> Vec3 {
    [
        (a[1] - a[0]) / 2_f64.sqrt(),
        (a[0] + a[1] + a[2]) / 3_f64.sqrt(),
        (a[0] + a[1] - 2. * a[2]) / 6_f64.sqrt(),
    ]
}

pub fn inner_tetrahedron() -> [Vec3; 4] {
    [[1., 1., 1.], [1., -1., -1.], [-1., 1., -1.], [-1., -1., 1.]]
        .map(|v| orient(scale(v, INNER_RADIUS / 3_f64.sqrt())))
}

/// Closest point on the boundary (callers supply points outside the tetrahedron).
pub fn closest_point_on_tetrahedron(q: Vec3) -> Vec3 {
    let t = inner_tetrahedron();
    [[0, 1, 2], [0, 3, 1], [0, 2, 3], [1, 3, 2]]
        .into_iter()
        .map(|[a, b, c]| closest_triangle(q, t[a], t[b], t[c]))
        .min_by(|a, b| dot(sub(q, *a), sub(q, *a)).total_cmp(&dot(sub(q, *b), sub(q, *b))))
        .expect("four tetrahedron faces")
}

// Voronoi regions of a triangle: vertices, edges, then face barycentrics.
fn closest_triangle(p: Vec3, a: Vec3, b: Vec3, c: Vec3) -> Vec3 {
    let ab = sub(b, a);
    let ac = sub(c, a);
    let ap = sub(p, a);
    let d1 = dot(ab, ap);
    let d2 = dot(ac, ap);
    if d1 <= 0. && d2 <= 0. {
        return a;
    }
    let bp = sub(p, b);
    let d3 = dot(ab, bp);
    let d4 = dot(ac, bp);
    if d3 >= 0. && d4 <= d3 {
        return b;
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0. && d1 >= 0. && d3 <= 0. {
        return add(a, scale(ab, d1 / (d1 - d3)));
    }
    let cp = sub(p, c);
    let d5 = dot(ab, cp);
    let d6 = dot(ac, cp);
    if d6 >= 0. && d5 <= d6 {
        return c;
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0. && d2 >= 0. && d6 <= 0. {
        return add(a, scale(ac, d2 / (d2 - d6)));
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0. && d4 - d3 >= 0. && d5 - d6 >= 0. {
        return add(b, scale(sub(c, b), (d4 - d3) / ((d4 - d3) + (d5 - d6))));
    }
    let denom = 1. / (va + vb + vc);
    add(a, add(scale(ab, vb * denom), scale(ac, vc * denom)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn bevel_distance_support_planes_and_tetrahedral_symmetry() {
        let mesh = rounded_tetrahedron();
        let tetra = inner_tetrahedron();
        let edge2 = dot(sub(tetra[0], tetra[1]), sub(tetra[0], tetra[1]));
        for i in 0..4 {
            for j in i + 1..4 {
                assert!(
                    (dot(sub(tetra[i], tetra[j]), sub(tetra[i], tetra[j])) - edge2).abs() < 1e-12
                );
            }
        }
        let mut feature_counts = [0; 3];
        for (&p, &n) in mesh.vertices.iter().zip(&mesh.normals) {
            let c = sub(p, scale(n, BEVEL_RADIUS));
            // n is a supporting normal of the inner convex tetrahedron at c.
            // This independently certifies c is the metric projection of p.
            let support: Vec<_> = tetra.iter().map(|&v| dot(n, sub(v, c))).collect();
            assert!(support.iter().all(|d| *d <= 1e-10));
            let touching = support.iter().filter(|d| d.abs() < 1e-10).count();
            assert!((1..=3).contains(&touching));
            feature_counts[touching - 1] += 1;
            let closest = closest_point_on_tetrahedron(p);
            assert!((dot(sub(p, closest), sub(p, closest)).sqrt() - BEVEL_RADIUS).abs() < 1e-10);
            let angle = std::f64::consts::TAU / 3.;
            let rotated = [
                p[0] * angle.cos() + p[2] * angle.sin(),
                p[1],
                -p[0] * angle.sin() + p[2] * angle.cos(),
            ];
            assert!(
                mesh.vertices
                    .iter()
                    .any(|&v| dot(sub(v, rotated), sub(v, rotated)) < 1e-20)
            );
        }
        assert!(
            feature_counts.iter().all(|&count| count > 0),
            "caps, fillets, and planes all present: {feature_counts:?}"
        );
    }

    #[test]
    fn rounded_mesh_has_unit_normals_closed_edges_and_valid_outward_triangles() {
        let mesh = rounded_tetrahedron();
        assert_eq!(mesh.vertices.len(), 258);
        assert_eq!(mesh.normals.len(), mesh.vertices.len());
        assert_eq!(mesh.indices.len(), 512 * 3);
        let mut edges = BTreeMap::<(u32, u32), (usize, i32)>::new();
        for normal in &mesh.normals {
            assert!((normal.iter().map(|v| v * v).sum::<f64>() - 1.).abs() < 1e-10);
        }
        for triangle in mesh.indices.as_chunks::<3>().0 {
            for &index in triangle {
                assert!((index as usize) < mesh.vertices.len());
            }
            let [a, b, c] = [
                mesh.vertices[triangle[0] as usize],
                mesh.vertices[triangle[1] as usize],
                mesh.vertices[triangle[2] as usize],
            ];
            let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
            let v = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
            let n = [
                u[1] * v[2] - u[2] * v[1],
                u[2] * v[0] - u[0] * v[2],
                u[0] * v[1] - u[1] * v[0],
            ];
            assert!(
                n.iter().zip(a).map(|(x, y)| x * y).sum::<f64>() > 1e-10,
                "outward nondegenerate triangle: {triangle:?}, a={a:?}, b={b:?}, c={c:?}, n={n:?}"
            );
            for (a, b) in [
                (triangle[0], triangle[1]),
                (triangle[1], triangle[2]),
                (triangle[2], triangle[0]),
            ] {
                let e = edges.entry((a.min(b), a.max(b))).or_default();
                e.0 += 1;
                e.1 += if a < b { 1 } else { -1 };
            }
        }
        assert!(
            edges
                .values()
                .all(|&(count, winding)| count == 2 && winding == 0)
        );
        assert_eq!(
            mesh.vertices.len() as i64 - edges.len() as i64 + (mesh.indices.len() / 3) as i64,
            2
        );
    }
}
