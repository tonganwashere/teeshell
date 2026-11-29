use crossterm::event::{self, Event, KeyCode, KeyEventKind};
use crossterm::terminal::{disable_raw_mode, enable_raw_mode};
use std::io;

fn main() -> io::Result<()> {
    enable_raw_mode()?;
    let result = read_keys();
    disable_raw_mode()?;
    result
}

fn read_keys() -> io::Result<()> {
    println!("press keys, q quits\r");

    loop {
        match event::read()? {
            Event::Key(key) if key.kind == KeyEventKind::Press => {
                println!("{:?} {:?}\r", key.code, key.modifiers);
                if key.code == KeyCode::Char('q') {
                    return Ok(());
                }
            }
            _ => {}
        }
    }
}
