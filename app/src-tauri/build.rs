fn main() {
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(
        tauri_build::AppManifest::new().commands(&[
            "provider_adapters",
            "glossary_list",
            "glossary_upsert",
            "glossary_delete",
            "provider_profile_save",
            "provider_profile_get",
            "provider_profile_list",
            "provider_profile_test",
            "session_start",
            "session_stop",
            "session_set_output_lang",
            "session_switch_provider",
        ]),
    ))
    .expect("failed to generate application permissions");
}
