use std::{
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

const CANCEL_POLL: Duration = Duration::from_millis(15);

#[derive(Clone, Debug)]
pub struct Ffmpeg {
    pub ffmpeg: PathBuf,
    pub ffprobe: PathBuf,
}

static GLOBAL: OnceLock<Result<Ffmpeg, String>> = OnceLock::new();

pub fn global() -> Result<&'static Ffmpeg, String> {
    GLOBAL
        .get_or_init(|| Ffmpeg::load_from_dir(None))
        .as_ref()
        .map_err(Clone::clone)
}

pub fn is_available() -> bool {
    if let Some(dir) = std::env::var_os("SYNC2GETHER_FFMPEG_DIR").filter(|v| !v.is_empty()) {
        return Ffmpeg::load_from_dir(Some(Path::new(&dir))).is_ok();
    }
    global().is_ok()
}

fn bin_name(base: &str) -> String {
    if cfg!(target_os = "windows") {
        format!("{base}.exe")
    } else {
        base.to_owned()
    }
}

fn configure_command(cmd: &mut Command) {
    cmd.stdin(Stdio::null());
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
}

fn verify_binary(path: &Path) -> bool {
    let mut cmd = Command::new(path);
    configure_command(&mut cmd);
    cmd.arg("-version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn find_pair_in(dir: &Path) -> Option<Ffmpeg> {
    let ffmpeg = dir.join(bin_name("ffmpeg"));
    let ffprobe = dir.join(bin_name("ffprobe"));
    (verify_binary(&ffmpeg) && verify_binary(&ffprobe)).then_some(Ffmpeg { ffmpeg, ffprobe })
}

impl Ffmpeg {
    pub fn load() -> Result<Self, String> {
        Self::load_from_dir(None)
    }

    pub fn load_from_dir(dir: Option<&Path>) -> Result<Self, String> {
        if let Some(explicit) = dir {
            return find_pair_in(explicit)
                .ok_or_else(|| "FFmpeg/ffprobe não encontrados no diretório informado.".into());
        }
        if let Some(env_dir) = std::env::var_os("SYNC2GETHER_FFMPEG_DIR").filter(|v| !v.is_empty())
        {
            return find_pair_in(Path::new(&env_dir))
                .ok_or_else(|| "FFmpeg/ffprobe não encontrados em SYNC2GETHER_FFMPEG_DIR.".into());
        }
        if let Ok(exe) = std::env::current_exe()
            && let Some(exe_dir) = exe.parent()
            && let Some(pair) = find_pair_in(exe_dir)
        {
            return Ok(pair);
        }
        let ffmpeg = PathBuf::from(bin_name("ffmpeg"));
        let ffprobe = PathBuf::from(bin_name("ffprobe"));
        if verify_binary(&ffmpeg) && verify_binary(&ffprobe) {
            return Ok(Ffmpeg { ffmpeg, ffprobe });
        }
        Err("FFmpeg e ffprobe não encontrados no sistema.".into())
    }

    pub fn run_probe(&self, args: &[String]) -> Result<Vec<u8>, String> {
        let mut cmd = Command::new(&self.ffprobe);
        configure_command(&mut cmd);
        let output = cmd
            .args(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .output()
            .map_err(|_| "Falha ao executar ffprobe.".to_owned())?;
        if !output.status.success() {
            return Err("ffprobe não conseguiu inspecionar o arquivo.".into());
        }
        Ok(output.stdout)
    }

    pub fn run_ffmpeg_cancellable(
        &self,
        args: &[String],
        cancel: &AtomicBool,
    ) -> Result<Vec<u8>, String> {
        if cancel.load(Ordering::Relaxed) {
            return Err("Segmento cancelado.".into());
        }
        let mut cmd = Command::new(&self.ffmpeg);
        configure_command(&mut cmd);
        let mut child = cmd
            .args(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| "Falha ao executar ffmpeg.".to_owned())?;
        let mut stdout = child
            .stdout
            .take()
            .ok_or_else(|| "Falha ao capturar saída do ffmpeg.".to_owned())?;
        let reader = std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = stdout.read_to_end(&mut buf);
            buf
        });
        let status = loop {
            if cancel.load(Ordering::Relaxed) {
                let _ = child.kill();
                let _ = child.wait();
                let _ = reader.join();
                return Err("Segmento cancelado.".into());
            }
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) => std::thread::sleep(CANCEL_POLL),
                Err(_) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = reader.join();
                    return Err("Falha ao aguardar ffmpeg.".into());
                }
            }
        };
        let bytes = reader.join().unwrap_or_default();
        if !status.success() {
            return Err("ffmpeg falhou ao converter o segmento.".into());
        }
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_ffmpeg_directory_fails_cleanly() {
        let res = Ffmpeg::load_from_dir(Some(Path::new("/nonexistent/sync2gether-ffmpeg")));
        assert!(res.is_err());
    }
}
