//! Numerical kernels for Studio's buried volume and solid angle views.
//! The sampled percentages and depth map share exactly the same grid.
#![forbid(unsafe_code)]

pub mod solid;
pub mod surface;

const N: usize = 33;

/// Coordinates and squared radii in Å and Å², relative to the probe center.
pub type Ligand = ([f64; 3], f64);

/// One pass over the samples produces global counts, quadrant counts and
/// a projection along the analysis axis. No point cloud survives a redraw.
#[derive(Clone, Debug, PartialEq)]
pub struct Grid {
    pub total: usize,
    pub buried: usize,
    /// Buried percentages in NW, NE, SW, SE order.
    pub quadrants: [f64; 4],
    columns: Box<[[(f32, f32); N]; N]>,
}

fn dot3(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn weights(v: f64) -> [(usize, f32); 2] {
    let pos = ((v + 1.) * 0.5).clamp(0., 1.) * (N - 1) as f64;
    let i = pos as usize;
    let f = pos.fract() as f32;
    [(i, 1. - f), ((i + 1).min(N - 1), f)]
}

impl Grid {
    /// Sample a sphere of radius 1–10 Å. The axes are expressed in the
    /// same frame as the ligand centers and stay fixed as the camera turns.
    pub fn sample(radius: f64, ligands: &[Ligand], [east, north, _]: [[f64; 3]; 3]) -> Self {
        let spacing = (radius / 16.).clamp(0.15, 0.30);
        let steps = (radius / spacing).ceil() as i32;
        let axis: Vec<_> = (-steps..=steps).map(|i| f64::from(i) * spacing).collect();
        let mut columns = Box::new([[(0_f32, 0_f32); N]; N]);
        let mut total = [0_usize; 4];
        let mut buried = [0_usize; 4];
        let mut slab = Vec::with_capacity(ligands.len());
        let mut occupied = vec![false; axis.len()];
        let r2 = radius * radius;
        for &x in &axis {
            let xx = x * x;
            if xx > r2 {
                continue;
            }
            // Reject whole planes, then rows, before testing individual
            // samples. Keep the original dx² + dy² + dz² comparison at the boundary.
            slab.clear();
            for &([a, b, c], rad2) in ligands {
                let dx = x - a;
                if dx * dx <= rad2 {
                    slab.push((b, c, dx * dx, rad2));
                }
            }
            for &y in &axis {
                let xy2 = xx + y * y;
                if xy2 > r2 {
                    continue;
                }
                occupied.fill(false);
                for &(b, c, dx2, rad2) in &slab {
                    let dy = y - b;
                    let dxy2 = dx2 + dy * dy;
                    if dxy2 > rad2 {
                        continue;
                    }
                    for (&z, hit) in axis.iter().zip(&mut occupied) {
                        let dz = z - c;
                        *hit |= dxy2 + dz * dz <= rad2;
                    }
                }
                for (&z, &hit) in axis.iter().zip(&occupied) {
                    if xy2 + z * z > r2 {
                        continue;
                    }
                    let p = [x, y, z];
                    let u = dot3(p, east);
                    let v = dot3(p, north);
                    let q = usize::from(u >= 0.) + 2 * usize::from(v < 0.);
                    total[q] += 1;
                    buried[q] += usize::from(hit);
                    let wx = weights(u / radius);
                    for (i, wy) in weights(-v / radius) {
                        for (j, weight) in wx {
                            let (filled, depth) = &mut columns[i][j];
                            *depth += weight * wy;
                            if hit {
                                *filled += weight * wy;
                            }
                        }
                    }
                }
            }
        }
        Self {
            total: total.iter().sum(),
            buried: buried.iter().sum(),
            quadrants: std::array::from_fn(|q| 100. * buried[q] as f64 / total[q].max(1) as f64),
            columns,
        }
    }

    /// Interpolate occupied and total depths separately before dividing,
    /// so columns near the rim are not dimmed by the empty background.
    pub fn depth_map(&self) -> image::RgbaImage {
        const SIZE: usize = 256;
        let coords = std::array::from_fn::<_, SIZE, _>(|i| {
            let t = (2. * i as f64 + 1.) / SIZE as f64 - 1.;
            (t, weights(t))
        });
        image::RgbaImage::from_fn(SIZE as u32, SIZE as u32, |x, y| {
            let (x, east) = coords[x as usize];
            let (y, south) = coords[y as usize];
            let r2 = x * x + y * y;
            if r2 > 1. {
                return image::Rgba([0; 4]);
            }
            let (mut sum, mut depth) = (0., 0.);
            for (iy, wy) in south {
                for (ix, wx) in east {
                    let (filled, total) = self.columns[iy][ix];
                    sum += filled * wx * wy;
                    depth += total * wx * wy;
                }
            }
            let t = if depth > 0. { sum / depth } else { 0. };
            let mut rgb = color(t);
            let grid_line = x.abs().min(y.abs()) < 0.006;
            if r2 > 0.974 || grid_line {
                let alpha = 0.57;
                rgb = rgb.map(|c| (f32::from(c) * (1. - alpha) + 255. * alpha) as u8);
            }
            if r2 < 0.0016 {
                rgb = if r2 < 0.00045 {
                    [20, 30, 45]
                } else {
                    [248, 252, 255]
                };
            }
            let [r, g, b] = rgb;
            image::Rgba([r, g, b, 255])
        })
    }
}

// Sequential, increasing luminance from empty (indigo) to filled (gold).
pub fn color(fraction: f32) -> [u8; 3] {
    let t = fraction.clamp(0., 1.) * 4.;
    let (lo, hi) = match t as u8 {
        0 => ([28, 42, 79], [39, 98, 155]),
        1 => ([39, 98, 155], [24, 157, 161]),
        2 => ([24, 157, 161], [102, 204, 154]),
        _ => ([102, 204, 154], [255, 223, 122]),
    };
    let mix = t - t.floor().min(3.);
    let channel = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * mix).round() as u8;
    [
        channel(lo[0], hi[0]),
        channel(lo[1], hi[1]),
        channel(lo[2], hi[2]),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn buried_map_keeps_east_to_the_right_and_north_up() {
        let grid = Grid::sample(
            3.5,
            &[([-1.7, 1.5, 0.], (1.70_f64 * 1.17).powi(2))],
            [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
        );
        let map = grid.depth_map();
        let nw = map.get_pixel(66, 73);
        let se = map.get_pixel(190, 183);
        assert!(nw[1] > se[1] + 80);
        assert_eq!(se.0, [28, 42, 79, 255]);
        assert_eq!(map.get_pixel(0, 0)[3], 0);
        assert_eq!(color(1.), [255, 223, 122]);
    }
}
