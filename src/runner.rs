use crate::client::health_check;
use std::io;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

pub struct ServerConfig<'a> {
    pub llama_server_path: &'a Path,
    pub model_path: &'a Path,
    pub port: u16,
    pub ctx_size: u32,
    pub n_gpu_layers: i32,
    pub device: Option<&'a str>,
    pub threads: Option<u32>,
    pub startup_timeout: Duration,
}

pub struct ServerGuard {
    child: Child,
    pub pid: u32,
}

impl ServerGuard {
    pub fn start(cfg: &ServerConfig<'_>) -> io::Result<Self> {
        let mut cmd = Command::new(cfg.llama_server_path);
        cmd.arg("-m")
            .arg(cfg.model_path)
            .arg("--host")
            .arg("127.0.0.1")
            .arg("--port")
            .arg(cfg.port.to_string())
            .arg("-c")
            .arg(cfg.ctx_size.to_string())
            .arg("-ngl")
            .arg(cfg.n_gpu_layers.to_string())
            .arg("--parallel")
            .arg("1")
            .stdout(Stdio::null())
            .stderr(Stdio::piped());

        if let Some(dev) = cfg.device {
            if !dev.is_empty() {
                cmd.arg("--device").arg(dev);
            }
        }
        if let Some(t) = cfg.threads {
            cmd.arg("-t").arg(t.to_string());
        }

        let mut child = cmd.spawn().map_err(|e| {
            io::Error::new(
                e.kind(),
                format!(
                    "Failed to launch {}: {e}",
                    cfg.llama_server_path.display()
                ),
            )
        })?;
        let pid = child.id();

        let deadline = Instant::now() + cfg.startup_timeout;
        while Instant::now() < deadline {
            if let Some(status) = child.try_wait()? {
                let mut err_out = String::new();
                if let Some(mut stderr) = child.stderr.take() {
                    use std::io::Read;
                    let _ = stderr.read_to_string(&mut err_out);
                }
                let tail: String = err_out
                    .lines()
                    .rev()
                    .take(15)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect::<Vec<_>>()
                    .join("\n");
                return Err(io::Error::other(format!(
                    "llama-server exited early ({status}).\n{tail}"
                )));
            }
            if health_check(cfg.port, Duration::from_millis(500)) {
                return Ok(Self { child, pid });
            }
            thread::sleep(Duration::from_millis(250));
        }

        let _ = child.kill();
        let _ = child.wait();
        Err(io::Error::new(
            io::ErrorKind::TimedOut,
            format!(
                "llama-server did not become healthy within {}s",
                cfg.startup_timeout.as_secs()
            ),
        ))
    }

    pub fn stop(mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for ServerGuard {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
