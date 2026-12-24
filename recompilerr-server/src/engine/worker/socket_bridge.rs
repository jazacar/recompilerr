use std::path::PathBuf;

use tokio::net::{TcpListener, UnixStream};

/// Offers a unix socket on a loopback port, because the tools of a build only know TCP. Runs until
/// the process ends.
pub async fn bridge_to_socket(listener: TcpListener, socket: PathBuf) {
    loop {
        let Ok((mut client, _)) = listener.accept().await else {
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            continue;
        };
        let socket = socket.clone();
        tokio::spawn(async move {
            match UnixStream::connect(&socket).await {
                Ok(mut server) => {
                    let _ = tokio::io::copy_bidirectional(&mut client, &mut server).await;
                }
                Err(err) => eprintln!("cannot connect to {:?}: {}", socket, err),
            }
        });
    }
}
