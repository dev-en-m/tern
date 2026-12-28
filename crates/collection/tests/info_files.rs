use std::fs;

use collection::{InfoFile, KeyValue, load_info, save_info};

#[test]
fn info_files_load_and_save() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("Users/folder.yml");
    fs::create_dir(dir.path().join("Users")).unwrap();
    let mut folder = load_info(&file).unwrap();
    assert_eq!(folder, InfoFile::default());
    folder.request.get_or_insert_default().headers = vec![KeyValue {
        name: "A".into(),
        value: "1".into(),
        disabled: None,
        other: Default::default(),
    }];
    save_info(&file, &folder).unwrap();
    let saved = load_info(&file).unwrap();
    assert_eq!(saved.request, folder.request);
    let info = saved.info.unwrap();
    assert_eq!(info.name.as_deref(), Some("Users"));
    assert_eq!(info.other["type"], "folder");

    let text = "info:\n  type: folder\n  color: red\nnote: keep\n";
    fs::write(&file, text).unwrap();
    save_info(&file, &load_info(&file).unwrap()).unwrap();
    let saved = load_info(&file).unwrap();
    assert_eq!(saved.other["note"], "keep");
    let info = saved.info.unwrap();
    assert_eq!(info.name.as_deref(), Some("Users"));
    assert_eq!(info.other["color"], "red");

    let root = dir.path().join("opencollection.yml");
    assert!(load_info(&root).is_err());
    fs::write(&root, "opencollection: 1.0.0\n").unwrap();
    let collection = load_info(&root).unwrap();
    save_info(&root, &collection).unwrap();
    assert_eq!(load_info(&root).unwrap(), collection);
    assert!(collection.info.is_none());
}
