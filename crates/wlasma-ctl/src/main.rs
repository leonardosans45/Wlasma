//! CLI ligero para enviar comandos IPC a `wlasma-session` vía Named Pipe.

#![forbid(unsafe_code)]

use std::process::ExitCode;

use wlasma_ipc::{default_pipe_name, send_command, ShellCommand, ShellResponse};

fn print_usage() {
    println!("Uso:");
    println!("  wlasma-ctl [--pipe <nombre_pipe>] ping");
    println!("  wlasma-ctl [--pipe <nombre_pipe>] launch <target>");
    println!("  wlasma-ctl [--pipe <nombre_pipe>] shutdown");
}

fn parse_args() -> Result<Option<(String, ShellCommand)>, String> {
    let mut args = std::env::args().skip(1);
    let mut pipe_name = default_pipe_name();
    let mut positional = Vec::new();

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--pipe" => {
                pipe_name = args
                    .next()
                    .ok_or_else(|| "falta el valor después de --pipe".to_string())?;
            }
            "-h" | "--help" => {
                print_usage();
                return Ok(None);
            }
            _ => positional.push(arg),
        }
    }

    let Some(subcommand) = positional.first().map(String::as_str) else {
        print_usage();
        return Err("falta un subcomando (ping | launch | shutdown)".to_string());
    };

    let command = match subcommand {
        "ping" if positional.len() == 1 => ShellCommand::Ping,
        "launch" if positional.len() >= 2 => ShellCommand::LaunchApp {
            target: positional[1..].join(" "),
        },
        "shutdown" if positional.len() == 1 => ShellCommand::Shutdown,
        "launch" => return Err("uso: wlasma-ctl launch <target>".to_string()),
        other => return Err(format!("subcomando o argumentos inválidos: {other}")),
    };

    Ok(Some((pipe_name, command)))
}

fn main() -> ExitCode {
    let (pipe_name, command) = match parse_args() {
        Ok(Some(parsed)) => parsed,
        Ok(None) => return ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("[wlasma-ctl] {err}");
            return ExitCode::FAILURE;
        }
    };

    match send_command(&pipe_name, &command) {
        Ok(ShellResponse::Pong) => {
            println!("Pong");
            ExitCode::SUCCESS
        }
        Ok(ShellResponse::Launched { target }) => {
            println!("Launched: {target}");
            ExitCode::SUCCESS
        }
        Ok(ShellResponse::ShuttingDown) => {
            println!("ShuttingDown");
            ExitCode::SUCCESS
        }
        Ok(ShellResponse::Error { message }) => {
            eprintln!("Error: {message}");
            ExitCode::FAILURE
        }
        Err(err) => {
            eprintln!("[wlasma-ctl] No se pudo comunicar con '{pipe_name}': {err}");
            ExitCode::FAILURE
        }
    }
}
