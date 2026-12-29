//! Who Orson's hands work for. The user allows them to use every app, so nobody may borrow them:
//! only the Orson Code they came with, and never from inside an agent's sandbox.

#[cfg(not(target_os = "macos"))]
fn main() {}

/// This program also plays the one at the other end: put where Orson Code would be, with `DOOR` set.
#[cfg(target_os = "macos")]
fn main() {
    use std::process::{Command, Stdio};
    if let Some(path) = std::env::var_os("DOOR") { return listen(path.as_ref()); }
    let dir = std::env::temp_dir().join(format!("orson-door-{}", std::process::id()));
    let (app, hands) = (dir.join("Fake.app/Contents/MacOS"), dir.join("Fake.app/Contents/Helpers/Orson Hands.app/Contents/MacOS/orson-hands"));
    for d in [&app, &hands.parent().unwrap().into()] { std::fs::create_dir_all(d).unwrap(); }
    std::fs::copy(env!("CARGO_BIN_EXE_orson-hands"), &hands).unwrap();
    for name in ["orson-code", "stranger"] { std::fs::copy(std::env::current_exe().unwrap(), app.join(name)).unwrap(); }
    let run = |boxed: bool, p: &std::path::Path| { if boxed { let mut c = Command::new("/usr/bin/sandbox-exec"); c.args(["-p", "(version 1)(allow default)"]).arg(p); c } else { Command::new(p) } };

    // It runs from a place of its own, and only knows Orson by the same one inside.
    let own = dir.join("Orson Hands.app/Contents/MacOS/orson-hands");
    std::fs::create_dir_all(own.parent().unwrap()).unwrap();
    std::fs::copy(&hands, &own).unwrap();
    let other_app = dir.join("Other.app/Contents/MacOS");
    std::fs::create_dir_all(&other_app).unwrap();
    std::fs::copy(std::env::current_exe().unwrap(), other_app.join("orson-code")).unwrap();

    for (who, their_box, our_box, works) in [("orson-code", false, false, true), ("stranger", false, false, false), ("orson-code", true, false, false), ("orson-code", false, true, false), ("../../../Other.app/Contents/MacOS/orson-code", false, false, false)] {
        let door = dir.join("door.sock");
        let _ = std::fs::remove_file(&door);
        let other = run(their_box, &app.join(who)).env("DOOR", &door).stdout(Stdio::piped()).spawn().unwrap();
        for _ in 0..200 { if door.exists() { break; } std::thread::sleep(std::time::Duration::from_millis(20)); }
        let mut us = run(our_box, &own).arg(&door).stderr(Stdio::null()).spawn().unwrap();
        let said = String::from_utf8(other.wait_with_output().unwrap().stdout).unwrap();
        let _ = us.wait();
        assert_eq!(said.contains("\"ok\""), works, "{who}, in a sandbox: {their_box}, hands in one: {our_box}, and got {said:?}");
        println!("{who}, in a sandbox: {their_box}, hands in one: {our_box}: {}", said.trim());
    }
    let _ = std::fs::remove_dir_all(&dir);
    println!("test result: ok. Orson's hands only work for Orson");
}

#[cfg(target_os = "macos")]
fn listen(path: &std::path::Path) {
    use std::io::{Read, Write};
    use std::time::{Duration, Instant};
    let door = std::os::unix::net::UnixListener::bind(path).unwrap();
    door.set_nonblocking(true).unwrap();
    let begun = Instant::now();
    // In a sandbox they never get as far as the door.
    while begun.elapsed() < Duration::from_secs(3) {
        let Ok((mut s, _)) = door.accept() else { std::thread::sleep(Duration::from_millis(20)); continue };
        s.set_nonblocking(false).unwrap();
        // This fails when they've already hung up, and then so does the rest.
        let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
        let _ = s.write_all(b"{\"id\":1,\"do\":\"apps\"}\n");
        let mut b = [0; 60];
        let n = s.read(&mut b).unwrap_or(0);
        println!("{}", if n > 0 { String::from_utf8_lossy(&b[..n]).into_owned() } else { "they hung up".into() });
        return;
    }
    println!("nobody came");
}
