//! Every child leads its own process group, which its own children join, so one
//! signal ends them all. If the app itself is killed there is nobody to send it;
//! a tool that was running then finishes alone into the scratch folder, which
//! the next start clears.

use std::os::unix::process::CommandExt;
use std::process::{Child, Command};

/// The nice value nearest to Windows' "below normal".
const NICE: i32 = 10;

pub fn prepare(cmd: &mut Command) {
    cmd.process_group(0);
}

pub struct Tree(libc::pid_t);

impl Tree {
    pub fn of(child: &Child) -> std::io::Result<Tree> {
        let group = child.id() as libc::pid_t;
        // Only a courtesy to other programs, so a refusal is no reason to stop.
        unsafe { libc::setpriority(libc::PRIO_PGRP, group as libc::id_t, NICE) };
        Ok(Tree(group))
    }

    pub fn kill(&self) {
        unsafe { libc::kill(-self.0, libc::SIGKILL) };
    }
}
