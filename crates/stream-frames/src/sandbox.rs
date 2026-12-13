//! The kernel-side fence around ffmpeg on Linux: a seccomp filter, applied in
//! the child between fork and exec, and a high OOM score once it runs.
//!
//! The filter allows everything except what a decoder working on pipes never
//! needs, and answers those calls with `EPERM` (not a kill: a refused call is
//! an error ffmpeg reports, which shows up in the log):
//! - networking: `socket`, `connect`, `bind`, `listen`, `accept`, `accept4`;
//! - opening a file for writing (`O_WRONLY`, `O_RDWR`, `O_CREAT`, `O_TRUNC`),
//!   `openat2`, `creat`, and every call that creates, renames, deletes or
//!   re-modes a file;
//! - reaching another process: `ptrace`, `process_vm_readv/writev`, `kill`,
//!   `tkill`, the `sigqueueinfo` calls, `pidfd_open`, `pidfd_send_signal`,
//!   and `tgkill` aimed at the server (ffmpeg's own `abort` uses `tgkill` on
//!   itself, which stays allowed).
//!
//! `execve` stays allowed: the filter is installed before ffmpeg itself is
//! exec'd. `no_new_privs` (set with it) means the exec can't gain anything.
//!
//! The filter is compiled once, in the server ([`init`]); the child only hands the
//! ready program to the kernel ([`seccompiler::apply_filter`]: one `prctl`
//! and one `seccomp` call, no allocation), so it is safe after fork.

use std::{collections::BTreeMap, sync::OnceLock};

use seccompiler::{
    BpfProgram, SeccompAction, SeccompCmpArgLen, SeccompCmpOp, SeccompCondition, SeccompFilter,
    SeccompRule, TargetArch,
};

static FILTER: OnceLock<Result<BpfProgram, String>> = OnceLock::new();

/// The OOM score ffmpeg runs with: the first process the kernel kills when
/// the container runs out of memory, before the server.
pub const OOM_SCORE_ADJ: &str = "1000";

/// Compiles the filter (once). Call at startup, so a failure is logged then
/// and not on the first clip; [`grab`](crate::grab) refuses to run ffmpeg
/// without it.
pub fn init() -> Result<(), String> {
    program().map(|_| ())
}

/// The compiled filter, or why there is none.
pub fn program() -> Result<&'static BpfProgram, String> {
    FILTER
        .get_or_init(|| build(std::process::id()))
        .as_ref()
        .map_err(Clone::clone)
}

/// Installs `prog` in the calling process. Meant for `pre_exec`: allocates
/// nothing and makes two async-signal-safe system calls.
pub fn apply(prog: &BpfProgram) -> std::io::Result<()> {
    seccompiler::apply_filter(prog).map_err(|e| match e {
        seccompiler::Error::Prctl(e) | seccompiler::Error::Seccomp(e) => e,
        _ => std::io::Error::from_raw_os_error(libc::EINVAL),
    })
}

/// Gives a running child the [`OOM_SCORE_ADJ`] score. Done by the server after
/// spawn, not by the child: the server is not dumpable, so between fork and exec
/// the child's `/proc` files belong to root; after exec they are its own
/// again, and raising a score needs no privilege.
pub fn raise_oom_score(pid: u32) -> std::io::Result<()> {
    std::fs::write(format!("/proc/{pid}/oom_score_adj"), OOM_SCORE_ADJ)
}

/// Makes the server non-dumpable: no core file, and another process of the same
/// user (a compromised ffmpeg, say) can't ptrace it or read its memory.
pub fn no_dumps() -> std::io::Result<()> {
    // SAFETY: prctl with integer arguments has no memory-safety preconditions.
    let rc = unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) };
    if rc == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

fn cond(arg: u8, op: SeccompCmpOp, value: u64) -> Result<SeccompCondition, String> {
    SeccompCondition::new(arg, SeccompCmpArgLen::Dword, op, value).map_err(|e| e.to_string())
}

fn rule(conds: Vec<SeccompCondition>) -> Result<SeccompRule, String> {
    SeccompRule::new(conds).map_err(|e| e.to_string())
}

/// The rules that refuse an open for writing, given where the flags are.
fn write_open(flags_arg: u8) -> Result<Vec<SeccompRule>, String> {
    let acc = u64::try_from(libc::O_ACCMODE).map_err(|e| e.to_string())?;
    let flag = |f: libc::c_int| u64::try_from(f).map_err(|e| e.to_string());
    Ok(vec![
        rule(vec![cond(
            flags_arg,
            SeccompCmpOp::MaskedEq(acc),
            flag(libc::O_WRONLY)?,
        )?])?,
        rule(vec![cond(
            flags_arg,
            SeccompCmpOp::MaskedEq(acc),
            flag(libc::O_RDWR)?,
        )?])?,
        rule(vec![cond(
            flags_arg,
            SeccompCmpOp::MaskedEq(flag(libc::O_CREAT)?),
            flag(libc::O_CREAT)?,
        )?])?,
        rule(vec![cond(
            flags_arg,
            SeccompCmpOp::MaskedEq(flag(libc::O_TRUNC)?),
            flag(libc::O_TRUNC)?,
        )?])?,
    ])
}

fn build(server_pid: u32) -> Result<BpfProgram, String> {
    let arch = TargetArch::try_from(std::env::consts::ARCH).map_err(|e| e.to_string())?;
    let mut rules: BTreeMap<i64, Vec<SeccompRule>> = BTreeMap::new();
    // An empty rule list refuses the call whatever its arguments.
    let always = [
        libc::SYS_socket,
        libc::SYS_socketpair,
        libc::SYS_connect,
        libc::SYS_bind,
        libc::SYS_listen,
        libc::SYS_accept,
        libc::SYS_accept4,
        libc::SYS_openat2,
        libc::SYS_unlinkat,
        libc::SYS_renameat,
        libc::SYS_renameat2,
        libc::SYS_mkdirat,
        libc::SYS_linkat,
        libc::SYS_symlinkat,
        libc::SYS_truncate,
        libc::SYS_fchmodat,
        libc::SYS_mknodat,
        libc::SYS_ptrace,
        libc::SYS_process_vm_readv,
        libc::SYS_process_vm_writev,
        libc::SYS_kill,
        libc::SYS_tkill,
        libc::SYS_rt_sigqueueinfo,
        libc::SYS_rt_tgsigqueueinfo,
        libc::SYS_pidfd_open,
        libc::SYS_pidfd_send_signal,
    ];
    for nr in always {
        rules.insert(nr, Vec::new());
    }
    // The older calls only x86_64 still has (aarch64 has the *at forms only).
    #[cfg(target_arch = "x86_64")]
    {
        for nr in [
            libc::SYS_creat,
            libc::SYS_unlink,
            libc::SYS_rename,
            libc::SYS_mkdir,
            libc::SYS_rmdir,
            libc::SYS_link,
            libc::SYS_symlink,
            libc::SYS_chmod,
            libc::SYS_mknod,
        ] {
            rules.insert(nr, Vec::new());
        }
        rules.insert(libc::SYS_open, write_open(1)?);
    }
    rules.insert(libc::SYS_openat, write_open(2)?);
    rules.insert(
        libc::SYS_tgkill,
        vec![rule(vec![cond(
            0,
            SeccompCmpOp::Eq,
            u64::from(server_pid),
        )?])?],
    );
    let errno = u32::try_from(libc::EPERM).map_err(|e| e.to_string())?;
    let filter = SeccompFilter::new(
        rules,
        SeccompAction::Allow,
        SeccompAction::Errno(errno),
        arch,
    )
    .map_err(|e| e.to_string())?;
    BpfProgram::try_from(filter).map_err(|e| e.to_string())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::{os::unix::process::CommandExt, process::Command};

    use super::*;

    const CHILD: &str = "STREAM_FRAMES_SANDBOX_CHILD";

    /// Runs only inside the child the next test spawns, under the filter.
    #[test]
    #[ignore = "run by sandboxed_child_cannot_write_connect_or_signal"]
    fn sandboxed_child() {
        let Some(dir) = std::env::var_os(CHILD) else {
            return;
        };
        let dir = std::path::PathBuf::from(dir);
        let eperm = |r: std::io::Result<()>| {
            assert_eq!(r.unwrap_err().raw_os_error(), Some(libc::EPERM));
        };
        // Reading still works.
        assert!(std::fs::read_to_string("/proc/self/status").is_ok());
        assert!(std::fs::read(dir.join("existing")).is_ok());
        // Writing, creating, deleting and renaming don't.
        eperm(std::fs::write(dir.join("new"), b"x"));
        eperm(
            std::fs::OpenOptions::new()
                .write(true)
                .open(dir.join("existing"))
                .map(drop),
        );
        eperm(
            std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(dir.join("existing"))
                .map(drop),
        );
        eperm(std::fs::remove_file(dir.join("existing")));
        eperm(std::fs::rename(dir.join("existing"), dir.join("moved")));
        eperm(std::fs::create_dir(dir.join("sub")));
        // No sockets.
        eperm(std::net::TcpStream::connect("127.0.0.1:9").map(drop));
        eperm(std::net::UdpSocket::bind("127.0.0.1:0").map(drop));
        // No signals to the parent (its pid is the filter's).
        // SAFETY: kill with signal 0 only checks; no memory involved.
        let rc = unsafe {
            libc::kill(
                libc::pid_t::try_from(std::os::unix::process::parent_id()).unwrap(),
                0,
            )
        };
        assert_eq!(rc, -1);
        assert_eq!(
            std::io::Error::last_os_error().raw_os_error(),
            Some(libc::EPERM)
        );
    }

    #[test]
    fn sandboxed_child_cannot_write_connect_or_signal() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("existing"), b"x").unwrap();
        let prog = program().unwrap();
        let mut cmd = Command::new(std::env::current_exe().unwrap());
        cmd.args([
            "--exact",
            "sandbox::tests::sandboxed_child",
            "--ignored",
            "--test-threads=1",
        ])
        .env(CHILD, dir.path());
        // SAFETY: `apply` allocates nothing and only makes two system calls.
        unsafe {
            cmd.pre_exec(|| apply(prog));
        }
        let out = cmd.output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(
            out.status.success(),
            "{text}{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(text.contains("1 passed"), "{text}");
        // Nothing was written or removed.
        assert!(dir.path().join("existing").exists());
        assert!(!dir.path().join("new").exists());
    }

    #[test]
    fn oom_score_is_raised_from_outside() {
        let mut child = Command::new("sleep").arg("5").spawn().unwrap();
        raise_oom_score(child.id()).unwrap();
        let score = std::fs::read_to_string(format!("/proc/{}/oom_score_adj", child.id())).unwrap();
        child.kill().unwrap();
        child.wait().unwrap();
        assert_eq!(score.trim(), OOM_SCORE_ADJ);
    }
}
