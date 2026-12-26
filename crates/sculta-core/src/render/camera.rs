use super::{OrthoCam, PolyMesh, Vec3};
use serde::Deserialize;
use std::collections::HashMap;

/// One frame of a camera path, in Sculta's right-handed Z-up scene coordinates.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Camera {
    pub eye: [f64; 3],
    pub target: [f64; 3],
    pub up: [f64; 3],
    pub width: usize,
    pub height: usize,
    pub ortho_height: Option<f64>,
    pub fov_y_degrees: Option<f64>,
    /// Optional Three.js-style lighting rig (fork extension). When absent,
    /// rendering is byte-for-byte the upstream studio rig.
    #[serde(default)]
    pub lighting: Option<Lighting>,
}

/// Directional light. `direction` points from the scene TOWARD the light
/// (like a Three.js DirectionalLight position relative to its target).
/// `color` is display sRGB in 0..=1.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DirectionalLight {
    pub direction: [f64; 3],
    #[serde(default = "default_white")]
    pub color: [f64; 3],
    #[serde(default = "default_one")]
    pub intensity: f64,
}

/// Hemisphere ambient light (Three.js HemisphereLight): sky color from
/// above, ground color from below, blended by the surface normal.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HemisphereLight {
    #[serde(default = "default_white")]
    pub sky: [f64; 3],
    #[serde(default = "default_white")]
    pub ground: [f64; 3],
    #[serde(default = "default_one")]
    pub intensity: f64,
}

/// Point light with smooth distance falloff to `range` (0 = infinite,
/// inverse-square-ish decay). Colors are display sRGB in 0..=1.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PointLight {
    pub position: [f64; 3],
    #[serde(default = "default_white")]
    pub color: [f64; 3],
    #[serde(default = "default_one")]
    pub intensity: f64,
    #[serde(default)]
    pub range: f64,
}

/// Soft shadow mapping from the key light: orthographic depth map +
/// PCF taps, applied per pixel after rasterization.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShadowOptions {
    /// Depth map resolution (clamped 128..=2048).
    #[serde(default = "default_shadow_size")]
    pub map_size: usize,
    /// How much a fully shadowed pixel darkens, 0..=1.
    #[serde(default = "default_shadow_strength")]
    pub strength: f64,
    /// Depth bias in scene units (acne guard).
    #[serde(default = "default_shadow_bias")]
    pub bias: f64,
    /// PCF radius in shadow texels (0 = hard, 1 = 3x3, 2 = 5x5).
    #[serde(default = "default_shadow_radius")]
    pub radius: i32,
}

fn default_white() -> [f64; 3] { [1.0, 1.0, 1.0] }
fn default_one() -> f64 { 1.0 }
fn default_shadow_size() -> usize { 1024 }
fn default_shadow_strength() -> f64 { 0.45 }
fn default_shadow_bias() -> f64 { 0.04 }
fn default_shadow_radius() -> i32 { 1 }

/// Three.js-style lighting options for camera renders (fork extension).
/// Every field is optional; an empty object keeps warm defaults close to
/// the studio rig but with colored lights. ACES tone mapping and sRGB
/// output (already in the renderer) use `exposure` as the multiplier.
#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lighting {
    #[serde(default)]
    pub hemisphere: Option<HemisphereLight>,
    #[serde(default)]
    pub key: Option<DirectionalLight>,
    #[serde(default)]
    pub fill: Option<DirectionalLight>,
    #[serde(default)]
    pub point: Option<PointLight>,
    /// Shadow mapping from the key light; requires `key`.
    #[serde(default)]
    pub shadow: Option<ShadowOptions>,
    /// ACES exposure multiplier (Three.js toneMappingExposure).
    #[serde(default)]
    pub exposure: Option<f64>,
    /// Cheap FXAA-style edge smoothing post pass.
    #[serde(default)]
    pub antialias: bool,
}

pub(super) struct Frame {
    pub axes: OrthoCam,
    pub eye: Vec3,
    center: [f64; 2],
    scale: f64,
    pub perspective: bool,
    pub near: f64,
    depth_origin: f64,
    depth_span: f64,
}

impl Frame {
    pub fn new(camera: &Camera, mesh: &PolyMesh) -> Result<Self, String> {
        if !(1..=2048).contains(&camera.width) || !(1..=2048).contains(&camera.height) {
            return Err("camera width and height must each be in 1..=2048".into());
        }
        let eye = Vec3::from_array(camera.eye);
        let direction = Vec3::from_array(camera.target) - eye;
        let axes = OrthoCam::from_dir(direction, Vec3::from_array(camera.up).normalized());
        if axes.right.len_sq() < 0.99 || !direction.len().is_finite() {
            return Err("eye, target and up must define a finite camera frame".into());
        }
        let height = camera.height as f64;
        let (scale, perspective) = match (camera.ortho_height, camera.fov_y_degrees) {
            (Some(h), None) if h.is_finite() && h > 0.0 => (height / h, false),
            (None, Some(a)) if a > 0.0 && a < 180.0 => {
                (height * 0.5 / (a.to_radians() * 0.5).tan(), true)
            }
            _ => {
                return Err("supply one positive ortho_height or fov_y_degrees in (0, 180)".into())
            }
        };
        let near = direction.len() * 1e-4;
        let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
        for &p in &mesh.verts {
            let d = (p - eye).dot(axes.fwd).max(near);
            lo = lo.min(d);
            hi = hi.max(d);
        }
        if perspective {
            // Negative reciprocal eye distance interpolates linearly on screen.
            lo = -1.0 / lo;
            hi = -1.0 / hi;
        }
        Ok(Self {
            axes,
            eye,
            center: [camera.width as f64 * 0.5, height * 0.5],
            scale,
            perspective,
            near,
            // Put the far plane at zero in perspective. When a face crosses the
            // near plane, visible depths otherwise cluster near 1 and rounding
            // can swallow small steps across a scanline. Depth differences
            // and the less-than comparison keep the same scale and direction.
            depth_origin: if perspective { hi } else { lo },
            depth_span: (hi - lo).max(1e-12),
        })
    }

    pub fn distance(&self, p: Vec3) -> f64 {
        (p - self.eye).dot(self.axes.fwd)
    }

    // Invert the perspective mapping at a projected corner. With the far plane
    // at zero, both terms have the same sign, even across a large depth range.
    pub fn reciprocal_distance(&self, depth: f32) -> f64 {
        debug_assert!(self.perspective);
        -(f64::from(depth) * self.depth_span + self.depth_origin)
    }

    pub fn buffer_depth(&self, d: f64) -> f64 {
        let z = if self.perspective { -1.0 / d } else { d };
        (z - self.depth_origin) / self.depth_span
    }

    pub fn project(&self, p: Vec3) -> [f64; 3] {
        let offset = p - self.eye;
        let d = offset.dot(self.axes.fwd);
        let s = if self.perspective {
            self.scale / d
        } else {
            self.scale
        };
        [
            self.center[0] + offset.dot(self.axes.right) * s,
            self.center[1] - offset.dot(self.axes.up) * s,
            d,
        ]
    }

    /// Reconstruct the world position of a pixel from its buffer depth.
    /// Inverse of `project` + `buffer_depth`; used by the shadow pass.
    pub fn unproject(&self, x: f64, y: f64, depth: f32) -> Vec3 {
        let d = if self.perspective {
            1.0 / self.reciprocal_distance(depth)
        } else {
            f64::from(depth) * self.depth_span + self.depth_origin
        };
        let s = if self.perspective { d / self.scale } else { 1.0 / self.scale };
        self.eye
            + self.axes.fwd * d
            + self.axes.right * ((x - self.center[0]) * s)
            + self.axes.up * ((self.center[1] - y) * s)
    }

    /// f32 twin of `unproject` for hot post passes (shadow grid).
    pub fn unproject_f32(&self, x: f32, y: f32, depth: f32) -> [f32; 3] {
        let d = if self.perspective {
            1.0 / self.reciprocal_distance(depth) as f32
        } else {
            depth * self.depth_span as f32 + self.depth_origin as f32
        };
        let sc = if self.perspective {
            d / self.scale as f32
        } else {
            1.0 / self.scale as f32
        };
        let eye = [self.eye.x as f32, self.eye.y as f32, self.eye.z as f32];
        let fwd = [self.axes.fwd.x as f32, self.axes.fwd.y as f32, self.axes.fwd.z as f32];
        let right = [self.axes.right.x as f32, self.axes.right.y as f32, self.axes.right.z as f32];
        let up = [self.axes.up.x as f32, self.axes.up.y as f32, self.axes.up.z as f32];
        let ox = (x - self.center[0] as f32) * sc;
        let oy = (self.center[1] as f32 - y) * sc;
        [
            eye[0] + fwd[0] * d + right[0] * ox + up[0] * oy,
            eye[1] + fwd[1] * d + right[1] * ox + up[1] * oy,
            eye[2] + fwd[2] * d + right[2] * ox + up[2] * oy,
        ]
    }

    // Clip against the near plane. Keep shared intersections
    // indexed so the feature-edge pass does not outline triangle boundaries.
    pub fn clip(&self, mesh: &PolyMesh) -> Option<PolyMesh> {
        if mesh.verts.iter().all(|&p| self.distance(p) >= self.near) {
            return None;
        }
        let mut out = PolyMesh::new();
        out.materials = mesh.materials.clone();
        out.smooth_angle_deg = mesh.smooth_angle_deg;
        out.weighted_normals = mesh.weighted_normals;
        out.verts = mesh.verts.clone();
        let has_spans = !mesh.smooth_spans().is_empty();
        let mut clipped_spans: Vec<crate::mesh::SmoothSpan> = Vec::new();
        let mut intersections = HashMap::new();
        for (i, face) in mesh.faces.iter().enumerate() {
            let faces_before = out.faces.len();
            if face
                .verts
                .iter()
                .all(|&v| self.distance(mesh.verts[v]) >= self.near)
            {
                out.faces.push(face.clone());
            } else {
                // Intersections share positions, but each face owns its corner colours.
                let has_colors = face.colors.len() == face.verts.len();
                for tri in mesh.triangulate_face_corners(i) {
                    let mut colors = Vec::new();
                    let mut clipped = smallvec::SmallVec::<[usize; 4]>::new();
                    for (u, v) in tri.into_iter().zip([tri[1], tri[2], tri[0]]) {
                        let (a, b) = (face.verts[u], face.verts[v]);
                        let (p, q) = (mesh.verts[a], mesh.verts[b]);
                        let (da, db) = (self.distance(p), self.distance(q));
                        if da >= self.near {
                            clipped.push(a);
                            if has_colors {
                                colors.push(face.colors[u]);
                            }
                        }
                        if (da < self.near && db > self.near) || (da > self.near && db < self.near)
                        {
                            let t = (self.near - da) / (db - da);
                            let k = crate::mesh::edge_key(a, b);
                            clipped.push(
                                *intersections
                                    .entry(k)
                                    .or_insert_with(|| out.add_vert(p + (q - p) * t)),
                            );
                            if has_colors {
                                let (x, y) = (face.colors[u], face.colors[v]);
                                colors.push(std::array::from_fn(|j| {
                                    x[j] + (y[j] - x[j]) * t as f32
                                }));
                            }
                        }
                    }
                    if clipped.len() >= 3 {
                        let index = out.add_face(clipped, face.op_id, None);
                        out.faces[index].mat_id = face.mat_id;
                        out.faces[index].colors = colors;
                    }
                }
            }
            if has_spans && out.faces.len() > faces_before {
                let (ang, wt) = mesh.face_smooth_policy(i);
                let end = out.faces.len();
                let same = clipped_spans.last().is_some_and(|last| {
                    last.weighted_normals == wt
                        && match (last.smooth_angle_deg, ang) {
                            (None, None) => true,
                            (Some(a), Some(b)) => (a - b).abs() <= 1e-9,
                            _ => false,
                        }
                });
                if same {
                    if let Some(last) = clipped_spans.last_mut() {
                        last.face_end = end;
                    }
                } else {
                    clipped_spans.push(crate::mesh::SmoothSpan {
                        face_end: end,
                        smooth_angle_deg: ang,
                        weighted_normals: wt,
                    });
                }
            }
        }
        if has_spans {
            out.set_smooth_spans(clipped_spans);
        }
        out.compact_unused_verts();
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clip_keeps_face_local_rgba_on_a_shared_edge() {
        let mut mesh = PolyMesh::new();
        let a = mesh.add_vert(Vec3::new(-1., 0., 0.));
        let b = mesh.add_vert(Vec3::new(1., 2., 0.));
        let c = mesh.add_vert(Vec3::new(-1., 2., 1.));
        let d = mesh.add_vert(Vec3::new(1., 0., -1.));
        let red = [1., 0., 0., 0.];
        let blue = [0., 0., 1., 1.];
        let green = [0., 1., 0., 1.];
        let first = mesh.add_face(vec![a, b, c], 3, None);
        mesh.faces[first].colors = vec![red, blue, green];
        let second = mesh.add_face(vec![b, a, d], 4, None);
        mesh.faces[second].colors = vec![green; 3];
        mesh.faces[second].mat_id = 1;

        // The near plane at y = 1 bisects both crossing edges of each triangle.
        let camera = Camera {
            eye: [0.; 3],
            target: [0., 10000., 0.],
            up: [0., 0., 1.],
            width: 128,
            height: 128,
            ortho_height: None,
            fov_y_degrees: Some(90.),
            lighting: None,
        };
        let cut = Frame::new(&camera, &mesh)
            .expect("valid camera")
            .clip(&mesh)
            .expect("near plane cuts mesh");
        let (quad, tri) = (&cut.faces[0], &cut.faces[1]);
        assert_eq!(quad.verts[0], tri.verts[1]);
        assert_eq!(
            quad.colors,
            [[0.5, 0., 0.5, 0.5], blue, green, [0.5, 0.5, 0., 0.5]]
        );
        assert_eq!(tri.colors, [green; 3]);
        assert_eq!((tri.op_id, tri.mat_id), (4, 1));
    }
}
