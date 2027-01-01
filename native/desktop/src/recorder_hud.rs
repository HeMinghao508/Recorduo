//! A private executable test harness. The recorder starts this same image
//! with --capture-session, which the ordinary Rust test runner cannot parse.
#![cfg(test)]
#![allow(dead_code, unused_imports)]
include!("app.rs");

fn main() {
    recording::joint::main();
}
