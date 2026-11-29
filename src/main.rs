use std::process::Command;

fn main() {
    let result = Command::new("cargo").arg("--version").status();

    match result {
        Ok(status) => println!("program finished: {status}"),
        Err(error) => eprintln!("could not start program: {error}"),
    }
}
