use anyhow::{Context, Result};
use futures_util::{SinkExt, StreamExt};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use tokio::net::TcpListener;
use tokio::sync::broadcast;
use tokio_tungstenite::tungstenite::Message;

/// A stateless WebSocket relay: it fans signed announcements out to every
/// connected client and keeps only an in-memory replay buffer of recent
/// announcements. Nothing survives a restart.
pub fn serve(bind: &str) -> Result<()> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async move { serve_async(bind).await })
}

async fn serve_async(bind: &str) -> Result<()> {
    let listener = TcpListener::bind(bind)
        .await
        .with_context(|| format!("binding {bind}"))?;
    let address = listener.local_addr()?;
    println!("RTGit relay listening on {address}");

    let (broadcast_tx, _) = broadcast::channel::<String>(1024);
    let recent: Arc<Mutex<VecDeque<String>>> = Arc::new(Mutex::new(VecDeque::new()));
    loop {
        let (stream, _) = listener.accept().await?;
        let tx = broadcast_tx.clone();
        let recent_for_client = recent.clone();
        tokio::spawn(async move {
            let Ok(socket) = tokio_tungstenite::accept_async(stream).await else {
                return;
            };
            let (mut sink, mut source) = socket.split();
            let mut receiver = tx.subscribe();

            let backlog: Vec<String> = recent_for_client
                .lock()
                .map(|buffer| buffer.iter().cloned().collect())
                .unwrap_or_default();

            // A client may connect only to publish and may never read
            // broadcasts. Sending the replay must not delay reading the
            // incoming frame, so the replay and the live fan-out run in an
            // independent task while the receive side starts immediately.
            let send_task = tokio::spawn(async move {
                for message in backlog {
                    if sink.send(Message::Text(message.into())).await.is_err() {
                        return;
                    }
                }
                loop {
                    match receiver.recv().await {
                        Ok(message) => {
                            if sink.send(Message::Text(message.into())).await.is_err() {
                                break;
                            }
                        }
                        Err(broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(broadcast::error::RecvError::Closed) => break,
                    }
                }
            });
            let recent_for_write = recent_for_client.clone();
            let receive_loop = async {
                while let Some(Ok(message)) = source.next().await {
                    match message {
                        Message::Text(text) => {
                            let text = text.to_string();
                            if let Ok(mut buffer) = recent_for_write.lock() {
                                buffer.push_back(text.clone());
                                while buffer.len() > 200 {
                                    buffer.pop_front();
                                }
                            }
                            let _ = tx.send(text);
                        }
                        Message::Close(_) => break,
                        _ => {}
                    }
                }
            };

            receive_loop.await;
            send_task.abort();
        });
    }
}
