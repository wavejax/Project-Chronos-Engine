//! A backup of a console that never existed: three made-up games and a menu in
//! the formats of the original, with none of its contents.
use super::{card, font, object, Bench};
use m2_psb::{Stream, Value};
use serde_json::json;
use std::{fs, path::PathBuf};

fn psb(value: serde_json::Value) -> Value {
    match value {
        serde_json::Value::Null => Value::Null,
        serde_json::Value::Bool(value) => Value::Bool(value),
        serde_json::Value::Number(number) => number.as_i64().map_or_else(|| Value::Float(number.as_f64().unwrap()), Value::Int),
        serde_json::Value::String(text) => Value::String(text),
        serde_json::Value::Array(items) => Value::Array(items.into_iter().map(psb).collect()),
        serde_json::Value::Object(fields) => Value::Object(fields.into_iter().map(|(name, value)| (name, psb(value))).collect()),
    }
}
fn menu_file(value: serde_json::Value) -> Vec<u8> {
    m2_psb::write(&psb(value), 4).unwrap()
}

/// A sheet with a red and a blue cover.
fn cover_sheet() -> Vec<u8> {
    let frames: Vec<_> = (0..2).map(|n| json!({"time": n, "type": 2, "content": {"src": "art", "icon": format!("game{n}")}})).collect();
    let layer = json!({"label": "front_00", "type": 0, "objTriPriority": 2, "children": [], "frameList": frames});
    let motion = json!({"layer": [layer], "layerIndexMap": {"front_00": 0}, "parameter": [], "priority": [], "lastTime": 2});
    let icon = |left: u32| json!({"left": left, "top": 0, "width": 240, "height": 240, "originX": 120.0, "originY": 120.0});
    let texture = object(vec![
        ("width", Value::Int(480)),
        ("height", Value::Int(240)),
        ("type", Value::String("RGBA8".into())),
        ("pixel", Value::Stream(Stream {
            index: 0,
            data: (0..480 * 240).flat_map(|n: u32| if n % 480 < 240 { [200, 30, 30, 255u8] } else { [30, 30, 200, 255] }).collect(),
        })),
    ]);
    let art = object(vec![("texture", texture), ("icon", psb(json!({"game0": icon(0), "game1": icon(240)})))]);
    let sheet = object(vec![
        ("object", psb(json!({"pkg": {"motion": {"front": motion, "thumb": motion}}}))),
        ("source", object(vec![("art", art)])),
    ]);
    m2_psb::write(&sheet, 4).unwrap()
}

impl Bench {
    /// `console` is 40 for a Japanese console and 41 for the others.
    pub fn console_backup(&self, console: &str) -> PathBuf {
        let backup = self.dir.path().join("BACKUP");
        let game = backup.join("game");
        fs::create_dir_all(game.join("system/roms")).unwrap();
        for name in ["m2engage", "libopus.so.0", "version", "shutdown.png"] {
            fs::write(game.join(name), format!("not really {name}")).unwrap();
        }
        for (name, seed) in [("card_j.pce.m", 901), ("card_u.pce.m", 902)] {
            fs::write(game.join("system/roms").join(name), m2_mzs::pack_default(&card(seed), name).unwrap()).unwrap();
        }
        self.archive_with_system_cards(&game.join("system/roms/disc_j.pcd"));

        let item = |tag: &str, name: &str, image: u32| {
            json!({
                "regionTag": tag, "name": name, "tname": name, "titlebar": 0, "ccolor": 0, "csize": 0, "players": 1, "demo_time": 0,
                "action": "Boot", "copy": "", "desc": "", "image": image,
                "sor_date": image, "sor_demo": image, "sor_genr": image, "sor_name": image, "sor_pnum": image,
            })
        };
        // Fifty places each: the Japanese and American menus, then both with English titles.
        let mut items = vec![json!({"regionTag": "DUMMY"}); 200];
        (items[0], items[1]) = (item("CARDJ", "カード", 0), item("DISCJ", "ディスク", 1));
        (items[100], items[101]) = (item("CARDJ", "Console Card", 0), item("DISCJ", "Console Disc", 1));
        (items[50], items[150]) = (item("CARDU", "Console Card US", 0), item("CARDU", "Console Card US", 0));
        let rom = |file: &str, arch: &str, country: &str| json!({"rom": format!("roms/{file}"), "arch": arch, "country": country, "preamp": 1.0});
        let profiles = json!({"root": {"m2epi": {"version": {
            "CARDJ": rom("card_j.pce", "tg16", "jp"),
            "CARDU": rom("card_u.pce", "tg16", "us"),
            "DISCJ": rom("disc_j.pcd", "tg16cd", "jp"),
        }}}});
        let menu_case = json!({"object": {"common_parts": {"motion": {"pkg": {"src": "pkg", "icon": "front"}}}}});

        let region = if console == "40" { "jp" } else { "us" };
        let resources = [
            ("system/config/system_prof.psb.m".to_owned(), menu_file(json!({"root": {"dev_id": console, "region": "japan"}}))),
            ("system/script/init.nut.m".to_owned(), b"not really a script".to_vec()),
            ("system/font/makoto_basefont.psb.m".to_owned(), font()),
            ("system/font/makoto_basefont_18pt.psb.m".to_owned(), font()),
            ("system/font/makoto_basefont_32pt.psb.m".to_owned(), font()),
            ("system/motion/titleselect_ui.psb.m".to_owned(), menu_file(menu_case)),
            (format!("0{console}/config/title_prof.psb.m"), menu_file(profiles)),
            (format!("0{console}/config/title_mode_top.psb.m"), menu_file(json!({"items": items}))),
            (format!("0{console}/motion/title_{region}_titleselect_jp.psb.m"), cover_sheet()),
            (format!("0{console}/motion/title_{region}_titleselect_us.psb.m"), cover_sheet()),
        ];
        // The original keeps everything but games and programs in one file.
        let (mut data, mut index) = (Vec::new(), serde_json::Map::new());
        for (path, bytes) in resources {
            let packed = m2_mzs::pack_default(&bytes, path.rsplit('/').next().unwrap()).unwrap();
            index.insert(path, json!([data.len(), packed.len()]));
            data.extend_from_slice(&packed);
        }
        fs::write(game.join("alldata.bin"), data).unwrap();
        let index = menu_file(json!({"file_info": index}));
        fs::write(game.join("alldata.psb.m"), m2_mzs::pack_default(&index, "alldata.psb.m").unwrap()).unwrap();
        backup
    }
}
