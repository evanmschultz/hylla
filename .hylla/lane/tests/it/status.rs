//! `lane status` reads every lane with its branch and owner.

use crate::common;

use common::{Fixture, code, stderr, stdout};

#[test]
fn status_names_each_lane_its_owner_and_state() {
    let fx = Fixture::new();
    let mine = fx.make_lane("mine-l");
    let loose = fx.make_lane("loose-l");
    fx.set_owner("mine-l", "astra5c");
    fx.write(&loose, "a.txt", "changed\n");
    let before = fx.git_text(&fx.main, &["for-each-ref"]);
    let out = fx.lane(&mine, &["status"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let text = stdout(&out);
    assert!(
        text.contains(&format!("{mine}  mine-l  astra5c  clean")),
        "{text}"
    );
    assert!(
        text.contains(&format!("{loose}  loose-l  -  dirty")),
        "{text}"
    );
    assert!(
        text.contains(&format!("{}  main  -  clean main", fx.main)),
        "{text}"
    );
    let bare_line = format!("{}  ", fx.root);
    assert!(!text.lines().any(|l| l.starts_with(&bare_line)), "{text}");
    assert_eq!(fx.git_text(&fx.main, &["for-each-ref"]), before);
}
