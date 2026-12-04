use super::*;

const INPUT: &str = "/run/display-home/native-player.webm";

pub(super) fn prepare_input() {
    assert!(!Path::new(INPUT).exists());
    let generated = ProcessCommand::new("/usr/bin/gst-launch-1.0")
        .uid(OWNER)
        .gid(OWNER)
        .args([
            "-q",
            "webmmux",
            "name=mux",
            "!",
            "filesink",
            &format!("location={INPUT}"),
            "videotestsrc",
            "num-buffers=900",
            "pattern=ball",
            "!",
            "video/x-raw,width=160,height=90,framerate=15/1",
            "!",
            "vp8enc",
            "deadline=1",
            "!",
            "queue",
            "!",
            "mux.video_0",
            "audiotestsrc",
            "num-buffers=2900",
            "wave=sine",
            "!",
            "audioconvert",
            "!",
            "vorbisenc",
            "!",
            "queue",
            "!",
            "mux.audio_0",
        ])
        .status()
        .unwrap();
    assert!(
        generated.success(),
        "generate private synthetic media without a capture device"
    );
    let metadata = std::fs::symlink_metadata(INPUT).unwrap();
    assert!(metadata.is_file() && metadata.uid() == OWNER && metadata.len() > 1024);
}

pub(super) async fn thumbnails(first_group: &std::fs::File) {
    let path = std::fs::read_link(format!("/proc/self/fd/{}", first_group.as_raw_fd())).unwrap();
    let root = path.parent().unwrap().parent().unwrap();
    let group = session_group(root, "41");
    const OUTPUT: &str = "/run/display-home/native-player-thumbnail.png";
    const SENTINEL: &[u8] = b"existing owner thumbnail is replaced by a PNG";
    {
        let _owner = crate::yuosd::client_identity::FsIdentityGuard::enter(OWNER).unwrap();
        std::fs::write(OUTPUT, SENTINEL).unwrap();
    }
    let mut reports = Vec::new();
    for existing in [true, false] {
        if !existing {
            let _owner = crate::yuosd::client_identity::FsIdentityGuard::enter(OWNER).unwrap();
            std::fs::remove_file(OUTPUT).unwrap();
        }
        let product = Product { case: 41, ..MEDIA };
        let (control, child_control) = bootstrap::pair().unwrap();
        let mut pam = spawn_pam("gui", "native-product", &group, Stdio::from(child_control));
        assert_eq!(
            status(&control, &pam, Instant::now() + Duration::from_secs(30)),
            *b"AUTH"
        );
        command(&control, b"CASE");
        command(&control, b"41..");
        let child = bootstrap::receive(
            control.as_fd(),
            *b"CHLD",
            Instant::now() + Duration::from_secs(5),
        )
        .unwrap();
        assert_eq!(
            kernel::sender(child.credentials).unwrap(),
            ProcessIdentity::child(&pam).unwrap()
        );
        let deadline = Instant::now() + Duration::from_secs(2);
        let launcher = loop {
            let process = ProcessIdentity::from_pidfd(child.descriptor.as_fd()).unwrap();
            if process.uid() == OWNER {
                break process;
            }
            assert!(Instant::now() < deadline);
            tokio::time::sleep(Duration::from_millis(5)).await;
        };
        assert_eq!(
            yuos_display_control::KernelLogin::of(&launcher)
                .unwrap()
                .owner_uid,
            OWNER
        );
        let parent = launch_parent(&launcher, 41);
        command(&control, b"RUN!");
        let deadline = Instant::now() + Duration::from_secs(25);
        let (session, retained, native) = loop {
            if let Some(session) = bound_gui_session(&parent, product) {
                let retained = retained_instance(&session);
                if let Some(native) = find_native(&retained, product) {
                    break (session, retained, native);
                }
            }
            assert!(
                pam.try_wait().unwrap().is_none() && Instant::now() < deadline,
                "{}",
                diagnostic("actual thumbnail ELF")
            );
            tokio::time::sleep(Duration::from_millis(5)).await;
        };
        startup_authority(&session, &parent, product);
        let window = yuos_display_control::Epoch(retained.instance.0).label();
        let runtime = Path::new("/run/yuos/gui").join(&window);
        command(&control, b"WAIT");
        assert_eq!(
            status(&control, &pam, Instant::now() + Duration::from_secs(20)),
            *b"PASS",
            "{}",
            diagnostic("thumbnail native outcome")
        );
        command(&control, b"CLSE");
        assert!(pam.wait().unwrap().success());
        assert!(observe().is_none(), "thumbnail mode created an unexpected GUI surface");
        assert!(yuos_display_control::identity::pidfd_exited(retained.process.as_fd()).unwrap());
        assert!(yuos_display_control::identity::pidfd_exited(native.pidfd.as_fd()).unwrap());
        assert!(!runtime.exists());
        assert!(
            std::fs::read_link(format!("/proc/self/fd/{}", retained.group.as_raw_fd()))
                .unwrap()
                .as_os_str()
                .as_encoded_bytes()
                .ends_with(b" (deleted)")
        );
        let png = std::fs::read(OUTPUT).unwrap();
        assert!(png.len() > 100 && png.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert_eq!(&png[12..16], b"IHDR");
        let width = u32::from_be_bytes(png[16..20].try_into().unwrap());
        let height = u32::from_be_bytes(png[20..24].try_into().unwrap());
        assert!(width > 0 && width <= 160 && height > 0 && height <= 90);
        assert_eq!(std::fs::metadata(OUTPUT).unwrap().uid(), OWNER);
        reports.push(serde_json::json!({"case":41,"existing":existing,"width":width,"height":height,
                    "actual_png":true,"native_exited":true,
                    "runtime_removed":true,"pam_exited":true}));
    }
    std::fs::write(
        "/run/gui-fixture/native-media-thumbnail.json",
        serde_json::to_vec_pretty(&reports).unwrap(),
    )
    .unwrap();
}
