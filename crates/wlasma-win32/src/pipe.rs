//! Servidor de Named Pipe encapsulado en `wlasma-win32` (único crate con `unsafe`).

use std::fs::OpenOptions;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, ERROR_PIPE_CONNECTED, HANDLE};
use windows::Win32::Storage::FileSystem::{FlushFileBuffers, ReadFile, WriteFile, PIPE_ACCESS_DUPLEX};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE, PIPE_TYPE_BYTE,
    PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
};

use crate::Win32Error;

const PIPE_BUFFER_SIZE: u32 = 4096;
const MAX_MESSAGE_BYTES: usize = 64 * 1024;

struct PipeHandle(HANDLE);

impl Drop for PipeHandle {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: `self.0` es un handle válido de Named Pipe propiedad de este wrapper.
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Ejecuta un servidor bloqueante de Named Pipe que procesa una línea JSONL por conexión.
///
/// Para detener el servidor desde otro hilo, establece `stop_flag` en `true` y llama a
/// [`wake_named_pipe`] para desbloquear `ConnectNamedPipe`.
pub fn serve_named_pipe<F>(
    pipe_name: &str,
    stop_flag: Arc<AtomicBool>,
    mut handler: F,
) -> Result<(), Win32Error>
where
    F: FnMut(&str) -> String,
{
    let wide_name = to_wide_null(pipe_name);

    while !stop_flag.load(Ordering::SeqCst) {
        // SAFETY: `wide_name` es una cadena UTF-16 terminada en NUL válida durante toda la llamada.
        let raw_handle = unsafe {
            CreateNamedPipeW(
                PCWSTR::from_raw(wide_name.as_ptr()),
                PIPE_ACCESS_DUPLEX,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
                PIPE_UNLIMITED_INSTANCES,
                PIPE_BUFFER_SIZE,
                PIPE_BUFFER_SIZE,
                0,
                None,
            )
        };
        if raw_handle.is_invalid() {
            return Err(Win32Error::PipeCreationFailed(
                windows::core::Error::from_win32(),
            ));
        }
        let handle = PipeHandle(raw_handle);

        // SAFETY: `handle.0` es un Named Pipe recién creado y aún no conectado.
        match unsafe { ConnectNamedPipe(handle.0, None) } {
            Ok(()) => {}
            Err(err) if err.code() == ERROR_PIPE_CONNECTED.to_hresult() => {}
            Err(err) => {
                if stop_flag.load(Ordering::SeqCst) {
                    break;
                }
                return Err(Win32Error::PipeConnectFailed(err));
            }
        }

        if stop_flag.load(Ordering::SeqCst) {
            // SAFETY: Desconexión limpia antes de cerrar el handle.
            unsafe {
                let _ = DisconnectNamedPipe(handle.0);
            }
            break;
        }

        let request_bytes = match read_line_from_pipe(handle.0) {
            Ok(bytes) => bytes,
            Err(_) => {
                // SAFETY: Si el cliente se desconectó abruptamente, liberamos la instancia y seguimos.
                unsafe {
                    let _ = DisconnectNamedPipe(handle.0);
                }
                continue;
            }
        };

        if request_bytes.is_empty() {
            // SAFETY: Conexión vacía (por ejemplo `wake_named_pipe`), desconectamos sin error.
            unsafe {
                let _ = DisconnectNamedPipe(handle.0);
            }
            continue;
        }

        let request_line = String::from_utf8_lossy(&request_bytes);
        let mut response = handler(&request_line);
        if !response.ends_with('\n') {
            response.push('\n');
        }

        let _ = write_all_to_pipe(handle.0, response.as_bytes());

        // SAFETY: Asegura el envío al cliente antes de desconectar y cerrar.
        unsafe {
            let _ = FlushFileBuffers(handle.0);
            let _ = DisconnectNamedPipe(handle.0);
        }
    }

    Ok(())
}

/// Realiza una conexión vacía al Named Pipe para desbloquear `ConnectNamedPipe` al apagar.
pub fn wake_named_pipe(pipe_name: &str) {
    let _ = OpenOptions::new().read(true).write(true).open(pipe_name);
}

fn read_line_from_pipe(handle: HANDLE) -> Result<Vec<u8>, Win32Error> {
    let mut data = Vec::new();
    let mut chunk = [0u8; 256];

    loop {
        if data.len() >= MAX_MESSAGE_BYTES {
            break;
        }
        let mut bytes_read = 0u32;
        // SAFETY: `handle` es válido y `chunk` es un búfer mutable en el stack.
        let result = unsafe { ReadFile(handle, Some(&mut chunk), Some(&mut bytes_read), None) };
        match result {
            Ok(()) => {
                if bytes_read == 0 {
                    break;
                }
                let slice = &chunk[..bytes_read as usize];
                if let Some(pos) = slice.iter().position(|&b| b == b'\n') {
                    data.extend_from_slice(&slice[..=pos]);
                    break;
                }
                data.extend_from_slice(slice);
            }
            Err(err) => {
                if !data.is_empty() {
                    break;
                }
                return Err(Win32Error::PipeIoFailed(err));
            }
        }
    }

    Ok(data)
}

fn write_all_to_pipe(handle: HANDLE, mut bytes: &[u8]) -> Result<(), Win32Error> {
    while !bytes.is_empty() {
        let mut written = 0u32;
        // SAFETY: `handle` es válido y `bytes` permanece vivo durante `WriteFile`.
        unsafe {
            WriteFile(handle, Some(bytes), Some(&mut written), None)
                .map_err(Win32Error::PipeIoFailed)?;
        }
        if written == 0 {
            break;
        }
        bytes = &bytes[written as usize..];
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs::OpenOptions;
    use std::io::{BufRead, BufReader, Write};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::thread;
    use std::time::Duration;

    use super::{serve_named_pipe, wake_named_pipe};

    #[test]
    fn named_pipe_roundtrip_and_clean_stop() {
        let pipe_name = format!(r"\\.\pipe\wlasma-test-pipe-{}", std::process::id());
        let stop_flag = Arc::new(AtomicBool::new(false));

        let server_pipe = pipe_name.clone();
        let server_stop = Arc::clone(&stop_flag);
        let server = thread::spawn(move || {
            serve_named_pipe(&server_pipe, server_stop, |line| {
                assert_eq!(line.trim(), "ping");
                "pong\n".to_string()
            })
        });

        let mut file = None;
        for _ in 0..20 {
            match OpenOptions::new().read(true).write(true).open(&pipe_name) {
                Ok(f) => {
                    file = Some(f);
                    break;
                }
                Err(_) => thread::sleep(Duration::from_millis(20)),
            }
        }
        let mut client = file.expect("el servidor Named Pipe debe aceptar conexión");
        client.write_all(b"ping\n").expect("escritura válida");
        client.flush().expect("flush válido");

        let mut reader = BufReader::new(client);
        let mut response = String::new();
        reader.read_line(&mut response).expect("lectura válida");
        assert_eq!(response, "pong\n");

        stop_flag.store(true, Ordering::SeqCst);
        wake_named_pipe(&pipe_name);

        let result = server.join().expect("el hilo servidor no debe entrar en pánico");
        assert!(result.is_ok());
    }
}
