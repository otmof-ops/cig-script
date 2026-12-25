fn run(code: &[u8]) -> u64 {
    let mut acc = 0u64; let mut pc = 0usize;
    let mut op = code[0];
    #[loop_match]
    loop {
        op = 'blk: {
            match op {
                0 => { acc += 1; pc += 1; #[const_continue] break 'blk 1; }
                1 => { acc *= 2; pc += 1; if pc >= code.len() { return acc; } #[const_continue] break 'blk 0; }
                _ => return acc,
            }
        }
    }
}
fn main() { println!("{}", run(&[0, 1, 0, 1])); }
