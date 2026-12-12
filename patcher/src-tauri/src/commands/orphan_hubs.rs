//! Detect and stop orphaned VS Code extension hubs

use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrphanHub {
    pub pid: u32,
    started_at_micros: u64,
    generation: u32,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum StopOutcome {
    #[cfg(target_os = "macos")]
    Stopped,
    #[cfg(target_os = "macos")]
    Changed,
    #[cfg(target_os = "macos")]
    Connected,
    #[cfg(target_os = "macos")]
    Unverified,
    #[cfg(target_os = "macos")]
    StillRunning,
    Unavailable,
}

pub(super) fn find(home: &Path) -> Vec<OrphanHub> {
    #[cfg(target_os = "macos")]
    return macos::find(home);
    #[cfg(not(target_os = "macos"))]
    {
        let _ = home;
        Vec::new()
    }
}

pub(super) fn stop_supported() -> bool {
    #[cfg(target_os = "macos")]
    return macos::signal_with_audit_token().is_some();
    #[cfg(not(target_os = "macos"))]
    false
}

pub(super) fn stop(home: &Path, hub: OrphanHub) -> Result<StopOutcome, String> {
    #[cfg(target_os = "macos")]
    return macos::stop(home, hub).map_err(|error| error.to_string());
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (home, hub);
        Ok(StopOutcome::Unavailable)
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use super::{OrphanHub, StopOutcome};
    use std::ffi::OsString;
    use std::io;
    use std::net::IpAddr;
    use std::path::Path;
    use std::process::Command;
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

    const WAIT: Duration = Duration::from_secs(5);
    const TASK_AUDIT_TOKEN: libc::task_flavor_t = 15;
    static STOP_LOCK: Mutex<()> = Mutex::new(());
    type AuditToken = [u32; 8];
    type SignalWithAuditToken = unsafe extern "C" fn(*const AuditToken, libc::c_int) -> libc::c_int;

    unsafe extern "C" {
        fn task_name_for_pid(
            task: libc::mach_port_t,
            pid: libc::pid_t,
            name: *mut libc::mach_port_t,
        ) -> libc::kern_return_t;
        fn mach_port_deallocate(
            task: libc::mach_port_t,
            name: libc::mach_port_t,
        ) -> libc::kern_return_t;
    }

    pub(super) fn find(home: &Path) -> Vec<OrphanHub> {
        let Ok(mut system) = System::new() else {
            return Vec::new();
        };
        system.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::nothing(),
        );
        let exe = home.join(".gemini/bin/agy");
        let mut hubs: Vec<_> = system
            .processes()
            .values()
            .filter(|process| process.name() == "agy" && process.parent() == Some(Pid::from_u32(1)))
            .filter_map(|process| inspect(&exe, process.pid().as_u32()))
            .filter(|hub| hub.is_leftover(connected_to_hub))
            .map(|hub| hub.identity)
            .collect();
        hubs.sort_unstable_by_key(|hub| hub.pid);
        hubs
    }

    pub(super) fn stop(home: &Path, expected: OrphanHub) -> io::Result<StopOutcome> {
        let _guard = STOP_LOCK
            .lock()
            .map_err(|_| io::Error::other("Could not acquire the hub shutdown lock"))?;
        let Some(signal) = signal_with_audit_token() else {
            return Ok(StopOutcome::Unavailable);
        };
        let exe = home.join(".gemini/bin/agy");
        let Some(hub) = inspect(&exe, expected.pid).filter(|hub| hub.identity == expected) else {
            return Ok(StopOutcome::Changed);
        };
        match connected_to_hub(hub.identity.pid, hub.port) {
            Some(false) => {}
            Some(true) => return Ok(StopOutcome::Connected),
            None => return Ok(StopOutcome::Unverified),
        }
        let Some(pid) = process_id(expected.pid) else {
            return Ok(StopOutcome::Changed);
        };
        if orphan_start_time(pid) != Some(expected.started_at_micros) {
            return Ok(StopOutcome::Changed);
        }
        // Darwin checks the token's PID generation while delivering the signal
        let result = unsafe { signal(&hub.token, libc::SIGTERM) };
        match result {
            0 => {}
            libc::ESRCH => return Ok(StopOutcome::Changed),
            error => return Err(io::Error::from_raw_os_error(error)),
        }

        let deadline = Instant::now() + WAIT;
        loop {
            let exited = match process_info(pid) {
                Some(info) => {
                    info.pbi_status == libc::SZOMB
                        || start_time(&info)
                            .is_some_and(|start| start != expected.started_at_micros)
                }
                None => process_missing(pid),
            };
            if exited {
                return Ok(StopOutcome::Stopped);
            }
            if Instant::now() >= deadline {
                return Ok(StopOutcome::StillRunning);
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    pub(super) fn signal_with_audit_token() -> Option<SignalWithAuditToken> {
        // Resolve at runtime so older macOS versions can still start the app
        let symbol =
            unsafe { libc::dlsym(libc::RTLD_DEFAULT, c"proc_signal_with_audittoken".as_ptr()) };
        if symbol.is_null() {
            return None;
        }
        Some(unsafe { std::mem::transmute::<*mut libc::c_void, SignalWithAuditToken>(symbol) })
    }

    struct VerifiedHub {
        identity: OrphanHub,
        token: AuditToken,
        vscode_pid: libc::pid_t,
        port: u16,
    }

    impl VerifiedHub {
        fn is_leftover(&self, connected: impl FnOnce(u32, u16) -> Option<bool>) -> bool {
            // VSCODE_PID belongs to the app, which can outlive the window's extension host
            process_missing(self.vscode_pid)
                || connected(self.identity.pid, self.port) == Some(false)
        }
    }

    fn inspect(exe: &Path, pid: u32) -> Option<VerifiedHub> {
        let native_pid = process_id(pid)?;
        let started_at_micros = orphan_start_time(native_pid)?;
        let token = audit_token(native_pid)?;
        let target = Pid::from_u32(pid);
        let mut system = System::new().ok()?;
        system.refresh_processes_specifics(
            ProcessesToUpdate::Some(&[target]),
            true,
            ProcessRefreshKind::nothing()
                .with_exe(UpdateKind::Always)
                .with_cmd(UpdateKind::Always)
                .with_environ(UpdateKind::Always),
        );
        let process = system.process(target)?;
        if process.exe()? != exe {
            return None;
        }
        let (vscode_pid, port) = extension_launch(exe, process.cmd(), process.environ())?;
        if vscode_pid == native_pid
            || audit_token(native_pid)? != token
            || orphan_start_time(native_pid)? != started_at_micros
        {
            return None;
        }
        Some(VerifiedHub {
            identity: OrphanHub {
                pid,
                started_at_micros,
                generation: token[7],
            },
            token,
            vscode_pid,
            port,
        })
    }

    fn process_id(pid: u32) -> Option<libc::pid_t> {
        libc::pid_t::try_from(pid).ok().filter(|pid| *pid > 1)
    }

    fn extension_launch(
        exe: &Path,
        args: &[OsString],
        env: &[OsString],
    ) -> Option<(libc::pid_t, u16)> {
        let [program, hub, port, store, extra @ ..] = args else {
            return None;
        };
        if program != exe.as_os_str()
            || hub != "--hub"
            || store != "--app_data_dir=antigravity"
            || !extra.iter().all(|arg| {
                arg.to_str()
                    .and_then(|arg| arg.strip_prefix("--add-dir="))
                    .is_some_and(|dir| Path::new(dir).is_absolute())
            })
            || !env.iter().any(|entry| entry == "ELECTRON_RUN_AS_NODE=1")
            || !env.iter().any(|entry| {
                entry == "VSCODE_ESM_ENTRYPOINT=vs/workbench/api/node/extensionHostProcess"
            })
        {
            return None;
        }
        let port = port.to_str()?.strip_prefix("--hub-port=")?.parse().ok()?;
        let mut hosts = env
            .iter()
            .filter_map(|entry| entry.to_str()?.strip_prefix("VSCODE_PID="));
        let host = process_id(hosts.next()?.parse().ok()?)?;
        (port != 0 && hosts.next().is_none()).then_some((host, port))
    }

    fn process_missing(pid: libc::pid_t) -> bool {
        (unsafe { libc::kill(pid, 0) == -1 })
            && io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
    }

    fn process_info(pid: libc::pid_t) -> Option<libc::proc_bsdinfo> {
        let mut info = std::mem::MaybeUninit::<libc::proc_bsdinfo>::uninit();
        let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
        let read = unsafe {
            libc::proc_pidinfo(
                pid,
                libc::PROC_PIDTBSDINFO,
                0,
                info.as_mut_ptr().cast(),
                size,
            )
        };
        (read == size).then(|| unsafe { info.assume_init() })
    }

    fn start_time(info: &libc::proc_bsdinfo) -> Option<u64> {
        (info.pbi_start_tvsec != 0)
            .then(|| info.pbi_start_tvsec * 1_000_000 + info.pbi_start_tvusec)
    }

    fn orphan_start_time(pid: libc::pid_t) -> Option<u64> {
        let info = process_info(pid)?;
        let user = unsafe { libc::geteuid() };
        if info.pbi_ppid != 1
            || info.pbi_uid != user
            || info.pbi_ruid != user
            || info.pbi_status == libc::SZOMB
        {
            return None;
        }
        start_time(&info)
    }

    #[allow(deprecated)]
    fn audit_token(pid: libc::pid_t) -> Option<AuditToken> {
        let task = unsafe { libc::mach_task_self() };
        let mut name = 0;
        if unsafe { task_name_for_pid(task, pid, &mut name) } != libc::KERN_SUCCESS {
            return None;
        }
        let mut token = [0; 8];
        let mut count = token.len() as u32;
        let read = unsafe {
            let read = libc::task_info(
                name,
                TASK_AUDIT_TOKEN,
                token.as_mut_ptr().cast(),
                &mut count,
            );
            mach_port_deallocate(task, name);
            read
        };
        // Darwin audit_token_to_pid and audit_token_to_pidversion fields
        (read == libc::KERN_SUCCESS && count == 8 && token[5] == pid as u32 && token[7] != 0)
            .then_some(token)
    }

    fn connected_to_hub(pid: u32, port: u16) -> Option<bool> {
        let output = Command::new("/usr/sbin/lsof")
            .args(["-nP", "-S2", "-a", "-p", &pid.to_string(), "-iTCP", "-FnT"])
            .output()
            .ok()?;
        if !output.status.success() || !output.stderr.is_empty() {
            return None;
        }
        check_hub_sockets(std::str::from_utf8(&output.stdout).ok()?, port)
    }

    fn check_hub_sockets(output: &str, hub_port: u16) -> Option<bool> {
        let mut listeners = Vec::new();
        let mut connections = Vec::new();
        let mut address = None;
        for line in output.lines() {
            if let Some(value) = line.strip_prefix('n') {
                if address.replace(value).is_some() {
                    return None;
                }
            } else if let Some(state) = line.strip_prefix("TST=") {
                let address = address.take()?;
                let local = address.split_once("->").map_or(address, |(local, _)| local);
                let (ip, port) = local.rsplit_once(':')?;
                let port = port.parse::<u16>().ok()?;
                if state == "LISTEN" {
                    if !ip
                        .trim_matches(['[', ']'])
                        .parse::<IpAddr>()
                        .ok()?
                        .is_loopback()
                    {
                        return None;
                    }
                    listeners.push(port);
                } else if address.contains("->") {
                    connections.push(port);
                } else {
                    return None;
                }
            }
        }
        (address.is_none() && listeners.contains(&hub_port))
            .then(|| connections.iter().any(|port| listeners.contains(port)))
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn a_reparented_hub_needs_verified_idle_sockets_while_vscode_is_running() {
            let hub = VerifiedHub {
                identity: OrphanHub {
                    pid: 42,
                    started_at_micros: 1000,
                    generation: 1,
                },
                token: [0; 8],
                vscode_pid: std::process::id() as libc::pid_t,
                port: 12345,
            };
            assert!(hub.is_leftover(|pid, port| {
                assert_eq!((pid, port), (42, 12345));
                Some(false)
            }));
            assert!(!hub.is_leftover(|_, _| Some(true)));
            assert!(!hub.is_leftover(|_, _| None));
        }

        #[test]
        fn only_matches_the_known_vscode_hub_launch() {
            let exe = "/Users/test/.gemini/bin/agy";
            let args = [
                exe,
                "--hub",
                "--hub-port=12345",
                "--app_data_dir=antigravity",
                "--add-dir=/Users/test/a project",
            ]
            .map(OsString::from);
            let env = [
                "ELECTRON_RUN_AS_NODE=1",
                "VSCODE_ESM_ENTRYPOINT=vs/workbench/api/node/extensionHostProcess",
                "VSCODE_PID=123",
            ]
            .map(OsString::from);
            let check =
                |args: &[OsString], env: &[OsString]| extension_launch(Path::new(exe), args, env);
            assert_eq!(check(&args, &env), Some((123, 12345)));
            assert_eq!(check(&args, &env[1..]), None);
            assert_eq!(check(&args, &env[..2]), None);
            assert_eq!(check(&args[..3], &env), None);
            for (index, value) in [
                (0, "/usr/local/bin/agy"),
                (1, "acp"),
                (2, "--hub-port=0"),
                (3, "--app_data_dir=antigravity-ide"),
                (4, "--some-custom-server-arg"),
            ] {
                let mut other = args.clone();
                other[index] = value.into();
                assert_eq!(check(&other, &env), None);
            }
        }

        #[test]
        fn outgoing_sockets_do_not_mask_a_client_or_an_unverified_listener() {
            let listener = "n127.0.0.1:12345\nTST=LISTEN";
            let outbound = "n192.0.2.1:49152->198.51.100.1:443\nTST=ESTABLISHED";
            let inbound = "n127.0.0.1:12345->127.0.0.1:49153\nTST=ESTABLISHED";
            let ipv6_listener = "n[::1]:12346\nTST=LISTEN";
            let ipv6_inbound = "n[::1]:12346->[::1]:49153\nTST=ESTABLISHED";
            let pending = "n127.0.0.1:12345->127.0.0.1:49153\nTST=SYN_RCVD";
            assert_eq!(
                check_hub_sockets(&format!("{listener}\n{outbound}"), 12345),
                Some(false)
            );
            assert_eq!(
                check_hub_sockets(&format!("{inbound}\n{listener}"), 12345),
                Some(true)
            );
            assert_eq!(
                check_hub_sockets(&format!("{listener}\n{pending}"), 12345),
                Some(true)
            );
            assert_eq!(
                check_hub_sockets(
                    &format!("{listener}\n{ipv6_listener}\n{ipv6_inbound}"),
                    12345
                ),
                Some(true)
            );
            assert_eq!(check_hub_sockets(outbound, 12345), None);
            assert_eq!(check_hub_sockets("n*:12345\nTST=LISTEN", 12345), None);
            let partial = "n127.0.0.1:12345->127.0.0.1:49153";
            for output in [
                format!("{listener}\n{partial}"),
                format!("{partial}\n{listener}"),
                format!("{listener}\nn127.0.0.1:12345\nTST=ESTABLISHED"),
            ] {
                assert_eq!(check_hub_sockets(&output, 12345), None);
            }
        }
    }
}
