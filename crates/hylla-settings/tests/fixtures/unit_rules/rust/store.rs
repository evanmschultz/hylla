#![allow(dead_code)]

extern crate alloc;

use std::collections::HashMap;
use std::fs::File;
use std::sync::{Arc, Mutex};

/// Largest number of entries a shard holds before it splits.
pub const SHARD_LIMIT: usize = 1024;

static GREETING: &str = "hello";

pub type Shared<T> = Arc<Mutex<T>>;

macro_rules! bail {
    ($msg:expr) => {
        return Err(StoreError::Invalid($msg.to_string()))
    };
}

#[derive(Debug)]
pub enum StoreError {
    Missing(String),
    Invalid(String),
}

#[repr(C)]
pub union Bits {
    int: u32,
    float: f32,
}

#[derive(Debug, Default)]
pub struct Store {
    entries: HashMap<String, Vec<u8>>,
    hits: u64,
}

pub struct Pair(pub u32, pub u32);

pub trait Backend {
    fn load(&self, key: &str) -> Result<Vec<u8>, StoreError>;
    fn name(&self) -> &str {
        "backend"
    }
}

pub trait Sized2: ?Sized {}

pub fn apply<F>(f: F) -> u32
where
    F: for<'a> Fn(&'a str) -> u32 + Send,
{
    f("x")
}

extern "C" {
    fn abs(input: i32) -> i32;
}

impl Store {
    pub fn new() -> Self {
        Store {
            entries: HashMap::new(),
            hits: 0,
        }
    }

    pub async fn warm(&mut self) {
        self.hits += 1;
    }

    pub const fn limit() -> usize {
        SHARD_LIMIT
    }

    pub unsafe fn raw_abs(v: i32) -> i32 {
        abs(v)
    }

    pub fn get(&mut self, key: &str) -> Result<&[u8], StoreError> {
        if key.is_empty() {
            bail!("empty key");
        }
        let found = self.entries.get(key);
        match found {
            Some(bytes) => {
                self.hits += 1;
                Ok(bytes)
            }
            None => Err(StoreError::Missing(key.to_string())),
        }
    }

    pub fn open_log(path: &str) -> std::io::Result<()> {
        let file = File::open(path)?;
        drop(file);
        Ok(())
    }

    pub fn boxed(value: u32) -> Box<u32> {
        let parsed = "7".parse::<u32>().unwrap_or(0);
        Box::new(value + parsed)
    }

    pub fn sum(pair: Pair) -> u32 {
        let Pair(a, b) = pair;
        a + b
    }

    pub fn locked(shared: Shared<u32>) -> u32 {
        let guard = shared.lock().expect("poisoned");
        let copy = *guard;
        std::thread::spawn(move || copy);
        if copy > 9 {
            panic!("too large");
        }
        copy
    }
}

impl Backend for Store {
    fn load(&self, key: &str) -> Result<Vec<u8>, StoreError> {
        let Store { entries, .. } = self;
        entries
            .get(key)
            .cloned()
            .ok_or_else(|| StoreError::Missing(key.to_string()))
    }
}

mod tests {
    use super::*;

    fn fresh() -> Store {
        Store::new()
    }
}
