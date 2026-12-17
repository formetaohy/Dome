use ambra::{Hosts, compile, compile_folder};
use std::fs;

fn reject(name: &str, source: &str) -> String {
    compile(name, source, &Hosts::new())
        .expect_err("the script holds a style fault")
        .message()
        .to_owned()
}

#[test]
fn valid_scripts_keep_the_style_rules() {
    let source = "\
component Motion {
    speed: float = 1.0,
    distance: float = 0.0,
}

global ticks: int = 0;

fn advance(value: float) -> float {
    if value > 0.0 {
        return value * 2.0;
    } else {
        return 0.0;
    }
}

system move(motion: write Motion) {
    let step = advance(1.0);
    motion.distance += motion.speed * step;
    for index in [1, 2] {
        ticks += index;
    }
    while ticks > 100 {
        ticks -= 100;
    }
}

schedule update {
    move,
}
";
    compile("valid.ama", source, &Hosts::new()).expect("the styled script checks");
}

#[test]
fn naming_rejects_non_snake_values_and_non_pascal_components() {
    let error = reject(
        "component.ama",
        "component motion {\n    speed: float,\n}\n",
    );
    assert!(error.contains("PascalCase"), "{error}");
    let error = reject("field.ama", "component Motion {\n    Speed: float,\n}\n");
    assert!(error.contains("snake_case"), "{error}");
    let error = reject("global.ama", "global Ticks: int = 0;\n");
    assert!(error.contains("snake_case"), "{error}");
    let error = reject("fn.ama", "fn Move() {\n}\n");
    assert!(error.contains("snake_case"), "{error}");
    let error = reject("system.ama", "system Move() {\n}\n");
    assert!(error.contains("snake_case"), "{error}");
    let error = reject(
        "param.ama",
        "component Motion {\n    speed: float,\n}\n\nsystem move(MotionData: read Motion) {\n}\n\nschedule update {\n    move,\n}\n",
    );
    assert!(error.contains("snake_case"), "{error}");
    let error = reject("let.ama", "boot {\n    let First = 1;\n}\n");
    assert!(error.contains("snake_case"), "{error}");
    let error = reject(
        "for.ama",
        "boot {\n    let items = [1, 2];\n    for Item in items {\n        log(text(Item));\n    }\n}\n",
    );
    assert!(error.contains("snake_case"), "{error}");
}

#[test]
fn layout_rejects_tabs_trailing_spaces_and_odd_indents() {
    let error = reject("tab.ama", "boot {\n\tlet value = 1;\n}\n");
    assert!(error.contains("tab"), "{error}");
    let error = reject("trail.ama", "boot {\n    let value = 1; \n}\n");
    assert!(error.contains("whitespace"), "{error}");
    let error = reject("odd.ama", "boot {\n   let value = 1;\n}\n");
    assert!(error.contains("outside four"), "{error}");
    let error = reject("deep.ama", "boot {\n        let value = 1;\n}\n");
    assert!(error.contains("indents"), "{error}");
    let error = reject("brace.ama", "boot { let value = 1;\n}\n");
    assert!(error.contains("brace"), "{error}");
    let error = reject("closing.ama", "boot {\n    let value = 1; }\n");
    assert!(
        error.contains("closing brace") || error.contains("one line"),
        "{error}"
    );
    let error = reject(
        "spacing.ama",
        "boot {\n    let value = 1; let other = 2;\n}\n",
    );
    assert!(error.contains("line of its own"), "{error}");
    let error = reject("top.ama", "    boot {\n    let value = 1;\n}\n");
    assert!(error.contains("first column"), "{error}");
}

#[test]
fn folder_compilation_reads_ama_files_recursively_and_ignores_other_extensions() {
    let root = std::env::temp_dir().join(format!("dome-ambra-style-folder-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("nested")).unwrap();
    fs::write(
        root.join("main.ama"),
        "fn one() -> int {\n    return 1;\n}\n",
    )
    .unwrap();
    fs::write(
        root.join("nested/other.ama"),
        "boot {\n    let value = one();\n}\n",
    )
    .unwrap();
    fs::write(root.join("ignored.amp"), "this is not ambra").unwrap();
    compile_folder(&root, &Hosts::new()).expect("the nested .ama files compile together");
    let _ = fs::remove_dir_all(&root);
}
