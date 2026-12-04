use nonsteam_core::{artwork, steam};
use std::fs;
use tempfile::TempDir;

#[test]
#[ignore = "uses the public Steam Store API"]
fn download_official_artwork_and_apply_shortcut() {
    let results = artwork::search("Portal 2").expect("Steam search");
    let portal = results
        .iter()
        .find(|item| item.name == "Portal 2")
        .expect("Portal 2 in Steam search");
    assert_eq!(portal.id, 620);

    let temp = TempDir::new().unwrap();
    let config = temp.path().join("userdata/123456/config");
    fs::create_dir_all(&config).unwrap();
    let exe = "/games/Portal 2/portal2.exe";
    let applied = steam::apply_game_with_check(
        temp.path(),
        Some("123456"),
        exe,
        "Portal 2",
        "",
        false,
    )
    .expect("apply shortcut");

    let installed = artwork::install(&applied.grid_dir, applied.appid, Some(portal.id))
        .expect("install artwork");
    assert!(installed.missing.is_empty(), "missing: {:?}", installed.missing);

    let portrait = applied.grid_dir.join(format!("{}p.png", applied.appid));
    let wide = applied.grid_dir.join(format!("{}.png", applied.appid));
    let hero = applied.grid_dir.join(format!("{}_hero.png", applied.appid));
    let icon = applied.grid_dir.join(format!("{}_icon.png", applied.appid));
    for path in [&portrait, &wide, &hero, &icon] {
        assert!(path.is_file(), "missing {}", path.display());
    }
    assert_eq!(image::image_dimensions(&portrait).unwrap(), (600, 900));
    assert_eq!(image::image_dimensions(&wide).unwrap(), (920, 430));
    assert_eq!(image::image_dimensions(&hero).unwrap(), (1920, 620));
    assert_eq!(image::image_dimensions(&icon).unwrap(), (256, 256));

    let games = steam::list_games(temp.path(), Some("123456")).unwrap();
    assert_eq!(games.len(), 1);
    assert_eq!(games[0].name, "Portal 2");
    assert_eq!(games[0].portrait.as_deref(), Some(portrait.as_path()));

    println!("appid={} files={}", applied.appid, installed.files.len());
}
