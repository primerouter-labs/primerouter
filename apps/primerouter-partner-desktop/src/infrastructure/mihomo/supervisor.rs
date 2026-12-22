use std::io;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

pub(crate) const ARGUMENT: &str = "--primerouter-mihomo-supervisor";

pub(crate) fn run_if_requested() -> Option<i32> {
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() != Some(std::ffi::OsStr::new(ARGUMENT)) {
        return None;
    }
    let Some(binary) = args.next() else {
        return Some(1);
    };
    let Some(root) = args.next() else {
        return Some(1);
    };
    if args.next().is_some() {
        return Some(1);
    }
    let mut command = Command::new(binary);
    command
        .arg("-d")
        .arg(&root)
        .arg("-f")
        .arg(std::path::Path::new(&root).join("config.yaml"))
        .stdin(Stdio::null())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    let Ok(mut child) = command.spawn() else {
        return Some(1);
    };
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = io::copy(&mut io::stdin().lock(), &mut io::sink());
        let _ = sender.send(());
    });
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status.code().unwrap_or(1)),
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return Some(1);
            }
            _ => {}
        }
        if !matches!(
            receiver.recv_timeout(Duration::from_millis(200)),
            Err(mpsc::RecvTimeoutError::Timeout)
        ) {
            let _ = child.kill();
            let _ = child.wait();
            return Some(0);
        }
    }
}
