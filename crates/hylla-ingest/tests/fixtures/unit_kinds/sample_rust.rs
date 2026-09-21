//! Declaration constructs a Rust file can carry.
#![allow(dead_code)]

extern crate std as other_std;

use std::fs::File;
use std::sync::{Arc, Mutex};

const MAX_ITEMS: usize = 16;

static NAME: &str = "sample";

type Shapes = Vec<Square>;

#[derive(Debug)]
pub struct Square {
    name: String,
    side: f64,
}

pub enum Color {
    Red,
    Green,
}

pub union Payload {
    as_int: i32,
    as_float: f32,
}

pub trait Shape {
    fn area(&self) -> f64;

    fn name(&self) -> &str;
}

impl Shape for Square {
    fn area(&self) -> f64 {
        self.side * self.side
    }

    fn name(&self) -> &str {
        &self.name
    }
}

pub mod inner {
    pub fn helper() -> u8 {
        0
    }
}

unsafe extern "C" {
    fn abs(input: i32) -> i32;
}

macro_rules! twice {
    ($v:expr) => {
        $v + $v
    };
}

pub fn total<T>(shapes: &[T]) -> f64
where
    T: Shape,
{
    let guard = Arc::new(Mutex::new(0.0f64));
    let mut sum = 0.0;
    for shape in shapes {
        let mut held = guard.lock().expect("poisoned");
        *held += shape.area();
        sum += shape.area();
    }
    sum
}

pub fn open(path: &str) -> f64 {
    let file = File::open(path);
    if file.is_err() {
        return 0.0;
    }
    drop(file);
    let Square { name, side } = Square {
        name: NAME.to_owned(),
        side: 1.0,
    };
    let _ = name;
    twice!(side)
}

pub fn spawn_one() {
    std::thread::spawn(|| {
        panic!("boom");
    });
}

pub fn apply<F>(f: F) -> f64
where
    F: for<'a> Fn(&'a str) -> f64,
{
    f(NAME)
}
