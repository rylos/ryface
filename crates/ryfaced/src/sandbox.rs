//! Self-sandboxing, independent of the init system (decision D-PORT): under systemd the
//! unit adds its own hardening on top, elsewhere this is the only layer.
//!
//! - Landlock: the filesystem is read-only except the state directory; device ioctls are
//!   allowed only under /dev; no execution of anything.
//! - seccomp: a deny-list of syscalls the daemon never needs (mount, ptrace, module
//!   loading, kexec, bpf, keyrings, reboot, swap, …) and no sockets except AF_UNIX.
//!
//! Both are best effort: an old kernel without Landlock or seccomp keeps working and the
//! result is logged (and shown by `ryface doctor` later).

use landlock::{
    ABI, Access, AccessFs, CompatLevel, Compatible, Ruleset, RulesetAttr, RulesetCreatedAttr,
    RulesetStatus, path_beneath_rules,
};
use std::path::Path;

pub fn apply(state_dir: &Path) -> String {
    let ll = match landlock(state_dir) {
        Ok(s) => s,
        Err(e) => format!("landlock failed: {e}"),
    };
    let sc = match seccomp() {
        Ok(()) => "seccomp on".to_string(),
        Err(e) => format!("seccomp failed: {e}"),
    };
    format!("{ll}, {sc}")
}

fn landlock(state_dir: &Path) -> Result<String, Box<dyn std::error::Error>> {
    // Newest ABI this crate knows; best-effort compatibility drops what the kernel lacks.
    let abi = ABI::V10;
    let all = AccessFs::from_all(abi);
    let read = AccessFs::from_read(abi);
    let _ = std::fs::create_dir_all(state_dir);
    let status = Ruleset::default()
        .set_compatibility(CompatLevel::BestEffort)
        .handle_access(all)?
        .create()?
        // Libraries, NSS, config, sysfs (camera discovery), procfs (lid state), D-Bus socket.
        .add_rules(path_beneath_rules(
            [
                "/usr",
                "/etc",
                "/sys",
                "/proc",
                "/run",
                "/lib",
                "/lib64",
                "/var/lib/sss",
            ],
            read | AccessFs::ResolveUnix,
        ))?
        // Camera nodes: read, write and ioctl.
        .add_rules(path_beneath_rules(
            ["/dev"],
            read | AccessFs::WriteFile | AccessFs::IoctlDev,
        ))?
        // Templates and host key.
        .add_rules(path_beneath_rules([state_dir], all & !AccessFs::Execute))?
        .restrict_self()?;
    Ok(match status.ruleset {
        RulesetStatus::FullyEnforced => "landlock fully enforced".into(),
        RulesetStatus::PartiallyEnforced => "landlock partially enforced (older kernel ABI)".into(),
        RulesetStatus::NotEnforced => "landlock not available on this kernel".into(),
    })
}

fn seccomp() -> Result<(), Box<dyn std::error::Error>> {
    use seccompiler::{
        BpfProgram, SeccompAction, SeccompCmpArgLen, SeccompCmpOp, SeccompCondition, SeccompFilter,
        SeccompRule,
    };
    use std::collections::BTreeMap;
    let denied: &[i64] = &[
        libc::SYS_mount,
        libc::SYS_umount2,
        libc::SYS_pivot_root,
        libc::SYS_chroot,
        libc::SYS_ptrace,
        libc::SYS_process_vm_readv,
        libc::SYS_process_vm_writev,
        libc::SYS_init_module,
        libc::SYS_finit_module,
        libc::SYS_delete_module,
        libc::SYS_kexec_load,
        libc::SYS_kexec_file_load,
        libc::SYS_bpf,
        libc::SYS_perf_event_open,
        libc::SYS_add_key,
        libc::SYS_request_key,
        libc::SYS_keyctl,
        libc::SYS_reboot,
        libc::SYS_swapon,
        libc::SYS_swapoff,
        libc::SYS_setns,
        libc::SYS_unshare,
        libc::SYS_execve,
        libc::SYS_execveat,
        libc::SYS_userfaultfd,
        libc::SYS_open_by_handle_at,
        libc::SYS_settimeofday,
        libc::SYS_clock_settime,
        libc::SYS_acct,
        libc::SYS_quotactl,
    ];
    let mut rules: BTreeMap<i64, Vec<SeccompRule>> = denied.iter().map(|&n| (n, vec![])).collect();
    // socket(domain != AF_UNIX) is refused.
    rules.insert(
        libc::SYS_socket,
        vec![SeccompRule::new(vec![SeccompCondition::new(
            0,
            SeccompCmpArgLen::Dword,
            SeccompCmpOp::Ne,
            libc::AF_UNIX as u64,
        )?])?],
    );
    let arch = if cfg!(target_arch = "aarch64") {
        seccompiler::TargetArch::aarch64
    } else if cfg!(target_arch = "riscv64") {
        seccompiler::TargetArch::riscv64
    } else {
        seccompiler::TargetArch::x86_64
    };
    let filter = SeccompFilter::new(
        rules,
        SeccompAction::Allow,
        SeccompAction::Errno(libc::EPERM as u32),
        arch,
    )?;
    let prog: BpfProgram = filter.try_into()?;
    seccompiler::apply_filter_all_threads(&prog)?;
    Ok(())
}
