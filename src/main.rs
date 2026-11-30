use std::io::{self, Write};
use std::process::Command;

fn main() {
    loop {
        print!("teesh> ");
        if let Err(error) = io::stdout().flush() {
            eprintln!("could not show prompt: {error}");
            return;
        }

        let mut line = String::new();
        match io::stdin().read_line(&mut line) {
            Ok(0) => {
                println!();
                return;
            }
            Ok(_) => {}
            Err(error) => {
                eprintln!("could not read input: {error}");
                return;
            }
        }

        let mut words = line.split_whitespace();
        let program = match words.next() {
            Some(word) => word,
            None => continue,
        };

        if program == "exit" {
            return;
        }

        if program == "cd" {
            match words.next() {
                Some(path) => {
                    if let Err(error) = env::set_current_dir(path) {
                        eprintln!("cd: {error}");
                    }
                }
                None => eprintln!("cd: missing path"),
            }
            continue;
        }

        match Command::new(program).args(words).status() {
            Ok(_) => {}
            Err(error) => eprintln!("teesh: {program}: {error}"),
        }
    }
}
