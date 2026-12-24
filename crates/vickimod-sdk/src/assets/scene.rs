//! Shared-atlas batches and local hit volumes. These are CPU transforms,
//! independent of any game entity or physics registration.
use super::{Error, Prop, Vertex};
use crate::math::Vec3;

fn dot(a: Vec3, b: Vec3) -> f32 {
    a.x * b.x + a.y * b.y + a.z * b.z
}
fn cross(a: Vec3, b: Vec3) -> Vec3 {
    Vec3::new(
        a.y * b.z - a.z * b.y,
        a.z * b.x - a.x * b.z,
        a.x * b.y - a.y * b.x,
    )
}

/// Z-up frame seated on the supplied surface. Its origin is the centre
/// of the base. The same rotation drives geometry and interaction bounds.
#[derive(Clone, Copy, Debug)]
pub struct Instance {
    origin: Vec3,
    axes: [Vec3; 3],
}
impl Instance {
    pub fn on_surface(origin: Vec3, heading: f32, up: Vec3) -> Option<Self> {
        if ![origin.x, origin.y, origin.z, heading]
            .into_iter()
            .all(f32::is_finite)
            || !(0.95..=1.05).contains(&up.length())
            || up.z < 0.90
        {
            return None;
        }
        let up = up.scale(1. / up.length());
        let (s, c) = heading.to_radians().sin_cos();
        let tangent = cross(Vec3::new(-s, c, 0.), up);
        let right = tangent.scale(1. / tangent.length());
        Some(Self {
            origin,
            axes: [right, cross(up, right), up],
        })
    }
    pub fn origin(self) -> Vec3 {
        self.origin
    }
    pub fn normal(self) -> Vec3 {
        self.axes[2]
    }
    fn rotate(self, [x, y, z]: [f32; 3]) -> Vec3 {
        self.axes[0].scale(x) + self.axes[1].scale(y) + self.axes[2].scale(z)
    }
    pub fn point(self, local: [f32; 3]) -> Vec3 {
        self.origin + self.rotate(local)
    }

    /// Distance to the closest point in an oriented volume. Use for trigger
    /// overlap or proximity tests. This does not block physical movement.
    pub fn distance_to_box(
        self,
        point: Vec3,
        half_width: f32,
        half_depth: f32,
        height: f32,
    ) -> Option<f32> {
        if ![half_width, half_depth, height]
            .into_iter()
            .all(|v| v.is_finite() && v > 0.)
        {
            return None;
        }
        let delta = point - self.origin;
        let [x, y, z] = self.axes.map(|v| dot(delta, v));
        if ![x, y, z].into_iter().all(f32::is_finite) {
            return None;
        }
        Some(
            Vec3::new(
                (x.abs() - half_width).max(0.),
                (y.abs() - half_depth).max(0.),
                z - z.clamp(0., height),
            )
            .length(),
        )
    }
}

/// Bake one to several instances using a shared material and a local origin.
/// Submit the result at that origin with zero yaw. All surfaces compete for
/// the same depth sample. No partial batch is returned on budget failure.
pub fn batch(prop: &Prop, origin: Vec3, instances: &[Instance]) -> Result<Prop, Error> {
    if instances.is_empty()
        || prop.vertices.len() < 3
        || prop.indices.len() < 3
        || !prop.indices.len().is_multiple_of(3)
        || prop
            .indices
            .iter()
            .any(|&i| usize::from(i) >= prop.vertices.len())
    {
        return Err(Error::Invalid(prop.texture.clone()));
    }
    if prop.vertices.len().saturating_mul(instances.len()) > 1024
        || prop.indices.len().saturating_mul(instances.len()) > 1536
    {
        return Err(Error::Budget);
    }
    let mut vertices = Vec::with_capacity(prop.vertices.len() * instances.len());
    let mut indices = Vec::with_capacity(prop.indices.len() * instances.len());
    for &instance in instances {
        let offset = vertices.len() as u16;
        for v in &prop.vertices {
            let Vec3 { x, y, z } = instance.origin - origin + instance.rotate(v.position);
            if ![x, y, z].iter().all(|n| n.abs() <= 5.)
                || !v.uv.iter().all(|n| (0.0..=1.).contains(n))
            {
                return Err(Error::Invalid(prop.texture.clone()));
            }
            vertices.push(Vertex {
                position: [x, y, z],
                uv: v.uv,
            });
        }
        indices.extend(prop.indices.iter().map(|&i| i + offset));
    }
    Ok(Prop {
        texture: prop.texture.clone(),
        vertices,
        indices,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn base() -> Prop {
        Prop {
            texture: "sample.atlas".into(),
            vertices: [[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]]
                .map(|position| Vertex {
                    position,
                    uv: [0., 1.],
                })
                .to_vec(),
            indices: vec![0, 1, 2],
        }
    }
    #[test]
    fn tilted_mesh_and_overlap_share_the_same_axes() {
        let origin = Vec3::new(10., 0., 3.);
        let i = Instance::on_surface(origin, 90., Vec3::new(0., 0.28, 0.96)).unwrap();
        let p = i.point([0.6, 0., 0.5]);
        assert_eq!(i.distance_to_box(p, 0.7, 0.3, 0.8), Some(0.));
        assert!((i.distance_to_box(p, 0.2, 0.3, 0.8).unwrap() - 0.4).abs() < 1e-5);
        assert!((dot(i.point([1., 0., 0.]) - origin, i.normal())).abs() < 1e-6);
        assert!(Instance::on_surface(origin, 10., Vec3::new(1., 0., 0.)).is_none());
        assert!(i.distance_to_box(p, 0., 0.3, 0.8).is_none());
    }
    #[test]
    fn batch_rebases_indices_and_rejects_bad_geometry_or_budget() {
        let up = Vec3::new(0., 0., 1.);
        let a = Instance::on_surface(Vec3::ZERO, 0., up).unwrap();
        let b = Instance::on_surface(Vec3::new(2., 0., 0.), 90., up).unwrap();
        let mut m = base();
        let out = batch(&m, Vec3::ZERO, &[a, b]).unwrap();
        assert_eq!(out.indices, [0, 1, 2, 3, 4, 5]);
        assert_eq!(out.vertices[4].position, [2., 1., 0.]);
        assert_eq!(batch(&m, Vec3::ZERO, &[a; 400]).unwrap_err(), Error::Budget);
        m.indices[2] = 3;
        assert!(batch(&m, Vec3::ZERO, &[a, b]).is_err());
    }
}
