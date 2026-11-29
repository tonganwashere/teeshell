use std::io;
use std::process::Command;

fn main() {
    let mut line = String::new();

    if let Err(error) = io::stdin().read_line(&mut line) {
        eprintln!("could not read input: {error}");
        return;
    }

    let program = line.trim();
    if program.is_empty() {
        eprintln!("no command entered");
        return;
    }

    match Command::new(program).status() {
        Ok(status) => println!("program finished: {status}"),
        Err(error) => eprintln!("could not start {program}: {error}"),
    }
}
