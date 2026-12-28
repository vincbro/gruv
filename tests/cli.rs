//! How the `gruv` command behaves around the programs it compiles.

#![cfg(unix)]

#[cfg(test)]
mod tests {
    use std::{
        ffi::OsStr,
        fs, io,
        os::unix::ffi::OsStrExt,
        path::{Path, PathBuf},
        process::{self, Command, Stdio},
    };

    fn gruv() -> Command {
        Command::new(env!("CARGO_BIN_EXE_gruv"))
    }

    /// Runs `gruv build --emit-c` with a pipe that has no reader as its output, and says what
    /// happened. Another test can fork a child between the pipe being made and its reader being
    /// dropped, and that child keeps the reader open until it execs, so a write can still
    /// succeed. That is the test's race and not the command's, which is why the caller tries
    /// again when the command exited with 0.
    fn build_into_a_closed_pipe() -> (Option<i32>, String) {
        let (reader, writer) = io::pipe().unwrap();
        drop(reader);
        let example = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/fib.gruv");
        let child = gruv()
            .args(["build", "--emit-c"])
            .arg(example)
            .stdout(writer)
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let output = child.wait_with_output().unwrap();
        (
            output.status.code(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
        )
    }

    #[test]
    fn closed_stdout_is_an_error() {
        const ATTEMPTS: usize = 50;
        let mut last = (None, String::new());
        for _ in 0..ATTEMPTS {
            last = build_into_a_closed_pipe();
            if last.0 != Some(0) {
                break;
            }
        }
        let (code, stderr) = last;
        assert_eq!(code, Some(1), "reported, not a panic: {stderr}");
        assert!(
            stderr.contains("could not write to stdout"),
            "says what failed: {stderr}"
        );
    }

    #[test]
    fn path_that_is_not_utf8_is_an_error() {
        let path = OsStr::from_bytes(b"missing-\xff.gruv");
        let output = gruv().arg("run").arg(path).output().unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(
            output.status.code(),
            Some(1),
            "reported, not a panic: {stderr}"
        );
        assert!(
            stderr.contains("could not read"),
            "it got as far as opening the file: {stderr}"
        );
    }

    #[test]
    fn build_writes_a_c_file_and_header_per_module() {
        let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("cli-{}", process::id()));
        let program = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/programs/modules_call");
        fs::create_dir_all(&folder).unwrap();
        let status = gruv()
            .arg("build")
            .arg(program.join("main.gruv"))
            .current_dir(&folder)
            .status()
            .unwrap();
        assert!(status.success(), "the program builds");

        let read = |name: &str| fs::read_to_string(folder.join("build/main").join(name)).unwrap();
        assert!(
            read("gruv.h").contains("static inline int32_t gruv_add_i32"),
            "helpers can inline"
        );
        assert!(
            read("gruv.c").contains("void gruv_panic"),
            "the runtime has its own file"
        );
        assert!(
            read("main.c").contains("#include \"player.h\""),
            "imports become includes"
        );
        assert!(
            read("player.h").contains("g_player__level_up"),
            "a pub proc is in the header"
        );
        assert!(
            !read("player.h").contains("g_player__one"),
            "a private proc is not"
        );
        assert!(
            read("player.c").contains("static int32_t g_player__one"),
            "it is static instead"
        );
        assert!(
            folder.join("build/main/main").exists(),
            "the executable is next to the C"
        );
        fs::remove_dir_all(&folder).unwrap();
    }

    /// A program with two procs that are wrong, in a folder of its own.
    fn two_broken_procs(name: &str) -> PathBuf {
        let folder =
            Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}-{}", process::id()));
        fs::create_dir_all(&folder).unwrap();
        let file = folder.join("main.gruv");
        fs::write(
            &file,
            "proc first() { let x = nothing; }\nproc second() { let y: @i32 = true; }\nproc main() { }\n",
        )
        .unwrap();
        file
    }

    #[test]
    fn run_prints_every_error_and_the_first_comes_first() {
        let file = two_broken_procs("every-error");
        let output = gruv().arg("run").arg(&file).output().unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{stderr}");
        let lines: Vec<_> = stderr.lines().collect();
        assert!(
            lines[0].ends_with("main.gruv:1:24: unknown variable `nothing`"),
            "the first error is first: {stderr}"
        );
        assert!(
            lines[1].ends_with("main.gruv:2:31: expected `i32`, found `bool`"),
            "the second proc is checked too: {stderr}"
        );
        fs::remove_dir_all(file.parent().unwrap()).unwrap();
    }

    #[test]
    fn run_and_build_print_each_error_once_with_its_code() {
        let file = two_broken_procs("once");
        for command in ["run", "build"] {
            let output = gruv().arg(command).arg(&file).output().unwrap();
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert_eq!(output.status.code(), Some(1), "{command}: {stderr}");
            let lines: Vec<_> = stderr.lines().collect();
            assert_eq!(lines.len(), 2, "{command}: one line per error: {stderr}");
            assert!(
                lines[0].starts_with("error[E0307]: ") && lines[0].contains("main.gruv:1:24: "),
                "{stderr}"
            );
            assert!(
                lines[1].starts_with("error[E0312]: ") && lines[1].contains("main.gruv:2:31: "),
                "{stderr}"
            );
            assert!(!stderr.contains("Error:"), "{command}: {stderr}");
        }
        let output = gruv()
            .args(["build", "--emit-c"])
            .arg(&file)
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&output.stderr).lines().count(), 2);
        assert_eq!(output.stdout, b"");
        fs::remove_dir_all(file.parent().unwrap()).unwrap();
    }

    #[test]
    fn check_says_ok_when_there_are_no_errors() {
        let example = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/fib.gruv");
        let output = gruv().arg("check").arg(&example).output().unwrap();
        assert_eq!(output.status.code(), Some(0));
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert_eq!(stdout, format!("ok: no errors in {}\n", example.display()));
        assert_eq!(output.stderr, b"");
    }

    #[test]
    fn a_module_used_with_a_dot_is_told_to_use_two_colons() {
        let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("dot-{}", process::id()));
        fs::create_dir_all(&folder).unwrap();
        fs::write(
            folder.join("shapes.gruv"),
            "pub proc one() @i32 { return 1; }\n",
        )
        .unwrap();
        let main = folder.join("main.gruv");
        fs::write(
            &main,
            "import shapes;\nproc main() @i32 { return shapes.one(); }\n",
        )
        .unwrap();
        let output = gruv().arg("run").arg(&main).output().unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{stderr}");
        assert!(
            stderr.contains("main.gruv:2:27: unknown variable `shapes`"),
            "{stderr}"
        );
        assert_eq!(stderr.lines().count(), 1, "{stderr}");
        assert!(stderr.contains("`shapes::item`"), "{stderr}");
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn check_prints_the_code_of_every_error() {
        let file = two_broken_procs("check-codes");
        let output = gruv().arg("check").arg(&file).output().unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{stderr}");
        assert!(stderr.contains("error[E0307]: "), "{stderr}");
        assert!(stderr.contains("error[E0312]: "), "{stderr}");
        fs::remove_dir_all(file.parent().unwrap()).unwrap();
    }

    #[test]
    fn explain_says_what_a_code_means() {
        let output = gruv().args(["explain", "E0344"]).output().unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success());
        assert!(stdout.starts_with("E0344: "), "{stdout}");
        let output = gruv().args(["explain", "E9999"]).output().unwrap();
        assert_eq!(output.status.code(), Some(1), "an unknown code fails");
    }

    // right-to-left C compilers are rare, so the C is what shows that the order does not
    // depend on them
    #[test]
    fn the_c_runs_effects_in_order_and_does_not_leave_it_to_the_compiler() {
        let program = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/programs");
        let output = gruv()
            .args(["build", "--emit-c"])
            .arg(program.join("order_call_arguments.gruv"))
            .output()
            .unwrap();
        let c = String::from_utf8_lossy(&output.stdout);
        let first = c
            .find("= g_order_call_arguments__t(1);")
            .expect("1 is stored");
        let second = c
            .find("= g_order_call_arguments__t(2);")
            .expect("2 is stored");
        let third = c
            .find("= g_order_call_arguments__t(3);")
            .expect("3 is stored");
        assert!(
            first < second && second < third,
            "stored in written order:\n{c}"
        );
        assert!(
            c.contains("g_order_call_arguments__sum3(gruv_t"),
            "the call takes the stored values, not calls:\n{c}"
        );
    }

    #[test]
    fn a_frozen_value_is_the_plain_value_in_c() {
        let program = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/programs");
        let output = gruv()
            .args(["build", "--emit-c"])
            .arg(program.join("freeze_is_one_value_in_c.gruv"))
            .output()
            .unwrap();
        let c = String::from_utf8_lossy(&output.stdout);
        assert!(
            c.contains("__show(gs_freeze_is_one_value_in_c__Config c)"),
            "`#Config` is passed by value, as `Config` is:\n{c}"
        );
        assert!(
            c.contains("__show(v0_config)"),
            "and the call passes the variable as it is:\n{c}"
        );
    }

    #[test]
    fn c_prints_one_item_with_the_lines_it_came_from() {
        let folder =
            Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("c-item-{}", process::id()));
        fs::create_dir_all(&folder).unwrap();
        let file = folder.join("main.gruv");
        fs::write(
            &file,
            "proc twice(a: @i32) @i32 {\n    return a * 2;\n}\n\nproc main() { }\n",
        )
        .unwrap();
        let by_name = gruv()
            .arg("c")
            .arg(&file)
            .args(["--item", "twice"])
            .output()
            .unwrap();
        let by_lines = gruv()
            .arg("c")
            .arg(&file)
            .args(["--lines", "2"])
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&by_name.stdout);
        assert!(by_name.status.success(), "{stdout}");
        assert!(stdout.starts_with("// from main.gruv:1-3\n"), "{stdout}");
        assert!(
            stdout.contains("g_main__twice("),
            "the whole function: {stdout}"
        );
        assert!(
            !stdout.contains("g_main__main"),
            "and nothing else: {stdout}"
        );
        assert_eq!(
            by_lines.stdout, by_name.stdout,
            "a line inside it gives the same item"
        );
        let missing = gruv()
            .arg("c")
            .arg(&file)
            .args(["--item", "nope"])
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&missing.stderr);
        assert_eq!(missing.status.code(), Some(1), "{stderr}");
        assert!(stderr.contains("error[E0009]"), "{stderr}");
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn c_of_a_broken_program_prints_its_errors() {
        let file = two_broken_procs("c-broken");
        let output = gruv().arg("c").arg(&file).output().unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{stderr}");
        assert!(stderr.contains("error[E0307]"), "{stderr}");
        assert!(output.stdout.is_empty(), "no C for a program with errors");
        fs::remove_dir_all(file.parent().unwrap()).unwrap();
    }
}
