use std::env;
use std::io::{self, Write};
use std::panic;
use std::process::Command;

#[cfg(unix)]
use nix::sys::signal::{SigHandler, Signal, signal};

fn main() {
    panic::set_hook(Box::new(|info| {
        eprintln!("teesh: internal error: {info}");
    }));

    // ignore SIGINT, children reset this to default on exec
    #[cfg(unix)]
    unsafe {
        let _ = signal(Signal::SIGINT, SigHandler::SigIgn);
    }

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
