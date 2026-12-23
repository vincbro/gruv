//! How the `gruv` command behaves around the programs it compiles.

#![cfg(unix)]

#[cfg(test)]
mod tests {
    use std::{
        ffi::OsStr,
        fs, io,
        os::unix::ffi::OsStrExt,
        path::Path,
        process::{self, Command, Stdio},
    };

    fn gruv() -> Command {
        Command::new(env!("CARGO_BIN_EXE_gruv"))
    }

    #[test]
    fn closed_stdout_is_an_error() {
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
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(
            output.status.code(),
            Some(1),
            "reported, not a panic: {stderr}"
        );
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
}
