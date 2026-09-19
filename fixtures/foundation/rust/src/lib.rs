mod shapes;

use shapes::{Shape, Square, area_sum};

pub fn total_area(side: f64) -> f64 {
    let square = Square { side };
    describe(&square) + area_sum(&[side])
}

pub fn describe(shape: &dyn Shape) -> f64 {
    shape.area()
}

pub fn trimmed_len(text: &str) -> usize {
    text.trim().len()
}
