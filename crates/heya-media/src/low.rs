//! A low priority for work that nobody waits for, for the processor and for
//! the disks. What the system refuses stays as it was. A network share, and a
//! file system such as ZFS, pay no attention to it.
use std::{ffi::OsStr, sync::LazyLock};
use tokio::process::Command;

/// Lowers the calling thread for good, and the threads that it starts: without
/// rights it cannot go back. Only Linux has this for one thread. Elsewhere it
/// does nothing, as it would change the whole program.
pub fn thread() {
    #[cfg(target_os = "linux")]
    {
        const THIS: libc::c_int = 0;
        /// `IOPRIO_WHO_PROCESS`, and best effort with the lowest level.
        const PROCESS: libc::c_int = 1;
        const LAST: libc::c_int = (2 << 13) | 7;
        // SAFETY: the calls take numbers alone, and change this thread only.
        unsafe {
            let now = libc::getpriority(libc::PRIO_PROCESS as _, THIS as _);
            libc::setpriority(libc::PRIO_PROCESS as _, THIS as _, now + 10);
            libc::syscall(libc::SYS_ioprio_set, PROCESS, THIS, LAST);
        }
    }
}

/// A program of low priority. Small tools of the system start it: to do the
/// same between fork and exec, a server with 2 GB of memory would stand still
/// for 15 ms each time. Without these tools the priority stays as it is.
pub fn command(program: impl AsRef<OsStr>) -> Command {
    behind(&LOWERED, program)
}

/// As [`command`], and the system kills the program when the thread that
/// starts it ends, also when the program is stopped. So start it from a thread
/// that stays. Only Linux with `setpriv` has this.
pub fn tied(program: impl AsRef<OsStr>) -> Option<Command> {
    static TIED: LazyLock<Option<Vec<&str>>> = LazyLock::new(|| {
        let mut before = vec!["setpriv", "--pdeathsig", "KILL"];
        let here = cfg!(target_os = "linux") && starts(&before);
        here.then(|| {
            before.extend(LOWERED.iter());
            before
        })
    });
    Some(behind(TIED.as_deref()?, program))
}

fn behind(before: &[&str], program: impl AsRef<OsStr>) -> Command {
    let Some((first, rest)) = before.split_first() else {
        return Command::new(program);
    };
    let mut command = Command::new(first);
    command.args(rest).arg(program);
    command
}

/// What stands before a program to lower it.
static LOWERED: LazyLock<Vec<&str>> = LazyLock::new(|| {
    let disk: &[&str] = match std::env::consts::OS {
        "linux" => &["ionice", "-c", "2", "-n", "7"],
        "macos" => &["taskpolicy", "-d", "utility"],
        _ => &[],
    };
    let processor: &[&str] = if cfg!(unix) {
        &["nice", "-n", "10"]
    } else {
        &[]
    };
    let usable = [disk, processor].into_iter().filter(|tool| starts(tool));
    usable.flatten().copied().collect()
});

fn starts(tool: &[&str]) -> bool {
    let Some((first, rest)) = tool.split_first() else {
        return false;
    };
    let mut try_it = std::process::Command::new(first);
    let done = try_it.args(rest).arg("true").output();
    done.is_ok_and(|done| done.status.success())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn own() -> i32 {
        // SAFETY: reads one number.
        unsafe { libc::getpriority(libc::PRIO_PROCESS as _, 0) }
    }

    #[tokio::test]
    async fn a_program_is_lowered_and_this_one_is_not() {
        let before = own();
        for command in [Some(command("sh")), tied("sh")].into_iter().flatten() {
            let mut ask = command;
            ask.args(["-c", "ps -o ni= -p $$"]);
            let told = ask.output().await.unwrap().stdout;
            let nice: i32 = String::from_utf8(told).unwrap().trim().parse().unwrap();
            assert!(nice > before, "{nice} is not above {before}");
        }
        assert_eq!(own(), before);
    }

    #[test]
    fn one_thread_leaves_the_others_as_they_are() {
        let before = own();
        let low = std::thread::spawn(|| {
            thread();
            own()
        });
        let low = low.join().unwrap();
        match cfg!(target_os = "linux") {
            true => assert_eq!(low, (before + 10).min(19)),
            false => assert_eq!(low, before),
        }
        assert_eq!(own(), before);
    }
}
