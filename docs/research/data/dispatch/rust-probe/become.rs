fn even(n: u64) -> bool { if n == 0 { true } else { become odd(n - 1) } }
fn odd(n: u64) -> bool { if n == 0 { false } else { become even(n - 1) } }
fn main() { println!("{}", even(10)); }
