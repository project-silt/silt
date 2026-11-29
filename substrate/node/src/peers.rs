//! Static peer endpoints carry consensus traffic. The operator interface stays on loopback.
use crate::{serve, Result, Shared};
use std::{
    net::{TcpListener, TcpStream},
    sync::{mpsc, Arc, Mutex},
    thread,
};

pub fn permitted(method: &str, path: &str) -> bool {
    let parts: Vec<_> = path.strip_prefix('/').unwrap_or("").split('/').collect();
    match method {
        "GET" => matches!(
            parts.as_slice(),
            ["sync", "tip"]
                | ["subnets", _, _, _]
                | ["holding", _, _, _]
                | ["sync", "hash", _]
                | ["sync", "blocks", _, _, _]
                | ["sync", "work", _, _, _, _]
                | ["pool"]
                | ["pool", _]
                | ["checkpoint", "branch", _]
                | ["vote", _, _, _, _]
                | ["bootstrap-ratification", _]
        ),
        "POST" => matches!(
            parts.as_slice(),
            ["checkpoint", "ballot"] | ["bootstrap-ratification", "vote"] | ["transaction"]
        ),
        _ => false,
    }
}

// A remote socket cannot occupy an operator connection slot. The two listeners
// own independent queues and worker threads; peer workers receive no control secret.
pub fn listen(listener: TcpListener, node: Shared, operator_secret: Option<String>) -> Result<()> {
    let (tx, rx) = mpsc::sync_channel::<TcpStream>(32);
    let rx = Arc::new(Mutex::new(rx));
    for _ in 0..4 {
        let (rx, node, secret) = (Arc::clone(&rx), Arc::clone(&node), operator_secret.clone());
        thread::spawn(move || loop {
            let connection = rx.lock().expect("connection receiver").recv();
            match connection {
                Ok(stream) => serve(&node, stream, secret.as_deref()),
                Err(_) => return,
            }
        });
    }
    for connection in listener.incoming() {
        match connection {
            Ok(stream) => match tx.try_send(stream) {
                Ok(()) | Err(mpsc::TrySendError::Full(_)) => {}
                Err(mpsc::TrySendError::Disconnected(_)) => {
                    return Err("connection workers stopped".into())
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e.to_string()),
        }
    }
    Ok(())
}
