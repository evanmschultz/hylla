pub trait Shape {
    fn area(&self) -> f64;
}

pub struct Square {
    pub side: f64,
}

impl Shape for Square {
    fn area(&self) -> f64 {
        self.side * self.side
    }
}

pub fn area_sum(sides: &[f64]) -> f64 {
    sides.iter().map(|side| side * side).sum()
}
