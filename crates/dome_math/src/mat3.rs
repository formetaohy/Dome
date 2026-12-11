use crate::Vec3;
use std::ops::{Mul, Sub};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mat3 {
    pub cols: [Vec3; 3],
}

impl Mat3 {
    pub const IDENTITY: Self = Self::from_cols(Vec3::X, Vec3::Y, Vec3::Z);

    pub const fn from_cols(x: Vec3, y: Vec3, z: Vec3) -> Self {
        Self { cols: [x, y, z] }
    }

    pub const fn from_diagonal(diagonal: Vec3) -> Self {
        Self::from_cols(
            Vec3::new(diagonal.x, 0.0, 0.0),
            Vec3::new(0.0, diagonal.y, 0.0),
            Vec3::new(0.0, 0.0, diagonal.z),
        )
    }

    pub fn col(&self, index: usize) -> Vec3 {
        self.cols[index]
    }

    pub fn row(&self, index: usize) -> Vec3 {
        Vec3::new(
            self.cols[0].to_array()[index],
            self.cols[1].to_array()[index],
            self.cols[2].to_array()[index],
        )
    }

    pub fn transpose(&self) -> Self {
        Self::from_cols(self.row(0), self.row(1), self.row(2))
    }

    pub fn determinant(&self) -> f32 {
        let first = self.row(0);
        let second = self.row(1);
        let third = self.row(2);
        first.x * (second.y * third.z - second.z * third.y)
            - first.y * (second.x * third.z - second.z * third.x)
            + first.z * (second.x * third.y - second.y * third.x)
    }

    pub fn inverse(&self) -> Self {
        let first = self.row(0);
        let second = self.row(1);
        let third = self.row(2);
        let determinant = self.determinant();
        assert!(determinant != 0.0, "a singular matrix has no inverse");
        let inverse = 1.0 / determinant;
        Self::from_cols(
            Vec3::new(
                second.y * third.z - second.z * third.y,
                second.z * third.x - second.x * third.z,
                second.x * third.y - second.y * third.x,
            ) * inverse,
            Vec3::new(
                first.z * third.y - first.y * third.z,
                first.x * third.z - first.z * third.x,
                first.y * third.x - first.x * third.y,
            ) * inverse,
            Vec3::new(
                first.y * second.z - first.z * second.y,
                first.z * second.x - first.x * second.z,
                first.x * second.y - first.y * second.x,
            ) * inverse,
        )
    }

    pub fn orthonormalized(self) -> Self {
        let x = self.col(0).normalize();
        let y = (self.col(1) - x * x.dot(self.col(1))).normalize();
        let z = x.cross(y);
        Self::from_cols(x, y, z)
    }

    pub fn uniform_scale(self) -> Option<f32> {
        let lengths = [
            self.col(0).length(),
            self.col(1).length(),
            self.col(2).length(),
        ];
        let widest = lengths.iter().copied().fold(0.0_f32, f32::max);
        if widest <= 0.0 {
            return None;
        }
        let tolerance = 1e-4 * widest;
        if lengths
            .iter()
            .any(|length| (length - widest).abs() > tolerance)
        {
            return None;
        }
        let orthogonal = 1e-4 * widest * widest;
        if self.col(0).dot(self.col(1)).abs() > orthogonal
            || self.col(0).dot(self.col(2)).abs() > orthogonal
            || self.col(1).dot(self.col(2)).abs() > orthogonal
        {
            return None;
        }
        (self.determinant() > 0.0).then_some(lengths[0])
    }

    pub fn max_singular(self) -> f32 {
        let mut gram = Mat3::from_cols(
            Vec3::new(
                self.col(0).dot(self.col(0)),
                self.col(1).dot(self.col(0)),
                self.col(2).dot(self.col(0)),
            ),
            Vec3::new(
                self.col(0).dot(self.col(1)),
                self.col(1).dot(self.col(1)),
                self.col(2).dot(self.col(1)),
            ),
            Vec3::new(
                self.col(0).dot(self.col(2)),
                self.col(1).dot(self.col(2)),
                self.col(2).dot(self.col(2)),
            ),
        );
        for _ in 0..24 {
            let candidates = [
                (gram.col(1).x.abs(), 0, 1),
                (gram.col(2).x.abs(), 0, 2),
                (gram.col(2).y.abs(), 1, 2),
            ];
            let (off, row, column) = candidates
                .into_iter()
                .max_by(|left, right| left.0.total_cmp(&right.0))
                .unwrap_or((0.0, 0, 1));
            if off == 0.0 {
                break;
            }
            let diagonal = gram.col(row).to_array()[row];
            let other = gram.col(column).to_array()[column];
            let theta = (other - diagonal) / (2.0 * gram.col(column).to_array()[row]);
            let sign = if theta >= 0.0 { 1.0 } else { -1.0 };
            let t = sign / (theta.abs() + theta.abs().hypot(1.0));
            let c = 1.0 / t.hypot(1.0);
            let s = t * c;
            let mut rotation = Mat3::IDENTITY;
            let mut tail = rotation.col(row).to_array();
            tail[row] = c;
            tail[column] = -s;
            rotation.cols[row] = Vec3::from_array(tail);
            let mut tail = rotation.col(column).to_array();
            tail[row] = s;
            tail[column] = c;
            rotation.cols[column] = Vec3::from_array(tail);
            gram = rotation.transpose() * gram * rotation;
        }
        let widest = gram.col(0).x.max(gram.col(1).y).max(gram.col(2).z).max(0.0);
        widest.sqrt() * 1.001
    }

    pub fn mul_vec3(self, vector: Vec3) -> Vec3 {
        self.cols[0] * vector.x + self.cols[1] * vector.y + self.cols[2] * vector.z
    }
}

impl Default for Mat3 {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Mul for Mat3 {
    type Output = Self;

    fn mul(self, other: Self) -> Self {
        Self::from_cols(
            self.mul_vec3(other.cols[0]),
            self.mul_vec3(other.cols[1]),
            self.mul_vec3(other.cols[2]),
        )
    }
}

impl Mul<Vec3> for Mat3 {
    type Output = Vec3;

    fn mul(self, vector: Vec3) -> Vec3 {
        self.mul_vec3(vector)
    }
}

impl Mul<f32> for Mat3 {
    type Output = Self;

    fn mul(self, scalar: f32) -> Self {
        Self::from_cols(
            self.cols[0] * scalar,
            self.cols[1] * scalar,
            self.cols[2] * scalar,
        )
    }
}

impl Sub for Mat3 {
    type Output = Self;

    fn sub(self, other: Self) -> Self {
        Self::from_cols(
            self.cols[0] - other.cols[0],
            self.cols[1] - other.cols[1],
            self.cols[2] - other.cols[2],
        )
    }
}
