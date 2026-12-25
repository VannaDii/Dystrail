use serde_json::{Value, json};

/// Test that all crossing i18n keys exist in all locales
#[test]
fn test_crossing_i18n_coverage() {
    let locales = [
        "ar", "en", "fr", "it", "pt", "zh", "bn", "es", "hi", "ja", "ru",
    ];
    for locale in &locales {
        let file_path = format!("i18n/{locale}.json");
        let content = std::fs::read_to_string(&file_path)
            .unwrap_or_else(|_| panic!("Failed to read {file_path}"));

        let json: Value = serde_json::from_str(&content)
            .unwrap_or_else(|_| panic!("Failed to parse JSON in {file_path}"));

        let missing_keys = collect_missing_keys(&json, &get_expected_crossing_keys());

        assert!(missing_keys.is_empty());
    }
}

/// Test interpolation structure is present in English locale
#[test]
fn test_crossing_i18n_interpolation_structure() {
    let content =
        std::fs::read_to_string("i18n/en.json").expect("Failed to read English locale file");

    let json: serde_json::Value =
        serde_json::from_str(&content).expect("Failed to parse English JSON");

    let cross = json.get("cross").expect("Missing cross section");

    // Test that interpolatable strings contain placeholders
    let detour_option = cross
        .get("options")
        .and_then(|o| o.get("detour"))
        .and_then(|v| v.as_str())
        .expect("Missing detour option");

    assert!(detour_option.contains("{days}"));
    assert!(detour_option.contains("{supplies}"));
    assert!(detour_option.contains("{pants}"));

    let bribe_option = cross
        .get("options")
        .and_then(|o| o.get("bribe"))
        .and_then(|v| v.as_str())
        .expect("Missing bribe option");

    assert!(bribe_option.contains("{cost}"));
}

/// Test that configuration JSON is valid
#[test]
fn test_crossing_config_structure() {
    let config_content = std::fs::read_to_string("static/assets/data/crossings.json")
        .expect("crossings.json should exist");

    let config: serde_json::Value =
        serde_json::from_str(&config_content).expect("crossings.json should be valid JSON");

    // Should have types section
    assert!(config.get("types").is_some());

    // Should have checkpoint and bridge_out
    let types = config.get("types").unwrap();
    assert!(types.get("checkpoint").is_some());
    assert!(types.get("bridge_out").is_some());

    // Should have global_mods and money sections
    assert!(config.get("global_mods").is_some());
    assert!(config.get("money").is_some());

    // Validate checkpoint structure
    let checkpoint = types.get("checkpoint").unwrap();
    assert!(checkpoint.get("detour").is_some());
    assert!(checkpoint.get("bribe").is_some());
    assert!(checkpoint.get("permit").is_some());

    // Validate detour has required fields
    let detour = checkpoint.get("detour").unwrap();
    assert!(detour.get("days").is_some());
    assert!(detour.get("supplies").is_some());
    assert!(detour.get("pants").is_some());
}

fn get_expected_crossing_keys() -> Vec<String> {
    vec![
        "cross.title".to_string(),
        "cross.prompt".to_string(),
        "cross.options.detour".to_string(),
        "cross.options.bribe".to_string(),
        "cross.options.permit".to_string(),
        "cross.options.back".to_string(),
        "cross.desc.detour".to_string(),
        "cross.desc.bribe".to_string(),
        "cross.desc.permit".to_string(),
        "cross.announce.detour_applied".to_string(),
        "cross.announce.bribe_paid_passed".to_string(),
        "cross.announce.bribe_paid_failed".to_string(),
        "cross.announce.permit_used_receipt".to_string(),
        "cross.announce.permit_used_tag".to_string(),
        "cross.announce.no_receipt_or_tag".to_string(),
        "cross.announce.insufficient_funds".to_string(),
        "cross.policy.shutdown".to_string(),
        "cross.types.checkpoint".to_string(),
        "cross.types.bridge_out".to_string(),
    ]
}

fn key_exists_in_json(json: &Value, key: &str) -> bool {
    let parts: Vec<&str> = key.split('.').collect();
    let mut current = json;

    for part in parts {
        match current.get(part) {
            Some(value) => current = value,
            None => return false,
        }
    }

    current.is_string()
}

fn collect_missing_keys(json: &Value, expected_keys: &[String]) -> Vec<String> {
    let mut missing_keys = Vec::new();
    for key in expected_keys {
        if !key_exists_in_json(json, key) {
            missing_keys.push(key.clone());
        }
    }
    missing_keys
}

#[test]
fn key_exists_in_json_returns_false_for_missing_key() {
    let sample = json!({ "cross": { "desc": { "present": "ok" } } });
    assert!(!key_exists_in_json(&sample, "cross.desc.missing"));
}

#[test]
fn missing_key_collection_pushes_missing_entries() {
    let sample = json!({ "cross": { "desc": { "present": "ok" } } });
    let expected = vec!["cross.desc.missing".to_string()];
    let missing = collect_missing_keys(&sample, &expected);
    assert_eq!(missing, expected);
}

/// A day the wagon is held shows this line on the travel screen, in every language.
#[test]
fn every_locale_has_text_for_a_day_the_wagon_is_held() {
    let mut locales = 0;
    for entry in std::fs::read_dir("i18n").expect("the i18n folder") {
        let path = entry.expect("a locale file").path();
        if path.extension().is_none_or(|ext| ext != "json") {
            continue;
        }
        let content = std::fs::read_to_string(&path).expect("a readable locale file");
        let json: Value = serde_json::from_str(&content).expect("valid JSON");
        let text = json["log"]["travel-blocked"].as_str().unwrap_or_default();
        assert!(!text.trim().is_empty(), "{} has no text", path.display());
        locales += 1;
    }
    assert_eq!(locales, 20);
}

/// The same five always travel. No language file or role file names a sixth traveller
/// or the retired Organizer role.
#[test]
fn no_file_names_a_sixth_traveller_or_the_organizer_role() {
    let five = [
        "journalist",
        "whistleblower",
        "lobbyist",
        "staffer",
        "satirist",
    ];
    let roles: Value = serde_json::from_str(
        &std::fs::read_to_string("static/assets/data/personas.json").expect("the role file"),
    )
    .expect("valid JSON");
    let mut role_ids: Vec<&str> = roles
        .as_object()
        .expect("roles by id")
        .keys()
        .map(String::as_str)
        .collect();
    role_ids.sort_unstable();
    let mut expected = five.to_vec();
    expected.sort_unstable();
    assert_eq!(role_ids, expected);

    let mut locales = 0;
    for entry in std::fs::read_dir("i18n").expect("the i18n folder") {
        let path = entry.expect("a locale file").path();
        if path.extension().is_none_or(|ext| ext != "json") {
            continue;
        }
        let content = std::fs::read_to_string(&path).expect("a readable locale file");
        let json: Value = serde_json::from_str(&content).expect("valid JSON");
        let persona = json["persona"].as_object().expect("a persona section");
        // A role is an entry with a name and a description.
        let mut named: Vec<&str> = persona
            .iter()
            .filter(|(_, entry)| entry.get("name").is_some() && entry.get("desc").is_some())
            .map(|(id, _)| id.as_str())
            .collect();
        named.sort_unstable();
        assert_eq!(named, expected, "{}", path.display());
        assert!(
            !content.contains("persona.organizer") && !content.contains("\"organizer\""),
            "{} still names the Organizer role",
            path.display()
        );
        // Travellers are numbered one to five wherever a file numbers them.
        for sixth in ["member.6", "member_6", "companion.5", "companion_5"] {
            assert!(!content.contains(sixth), "{} has {sixth}", path.display());
        }
        locales += 1;
    }
    assert_eq!(locales, 20);
}
