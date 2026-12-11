use super::*;

#[test]
fn serde_input_defaults_are_preserved_without_changing_output_types() {
    let file = syn::parse_file(
        r#"
            #[derive(TS)]
            #[serde(default)]
            struct Config { enabled: bool, name: String }
            #[derive(TS)]
            struct Model {
                id: String,
                #[serde(default = "stream_default")]
                stream: bool,
                #[serde(default, rename = "displayName")]
                display_name: String,
            }
            #[derive(TS)]
            #[serde(tag = "type", content = "args", rename_all = "snake_case")]
            enum Command {
                PreviewTagging { ids: Vec<String>, #[serde(default)] policy: String },
                GetConfig,
            }
            struct Private { #[serde(default)] ignored: String }
            "#,
    )
    .unwrap();
    let mut metadata = Map::new();
    collect_items(&file.items, &mut metadata).unwrap();
    assert_eq!(metadata["Config"]["optional"], json!(["enabled", "name"]));
    assert_eq!(
        metadata["Model"]["optional"],
        json!(["displayName", "stream"])
    );
    assert_eq!(metadata["Command"]["tag"], "type");
    assert_eq!(metadata["Command"]["content"], "args");
    assert_eq!(
        metadata["Command"]["variants"]["preview_tagging"]["optional"],
        json!(["policy"])
    );
    assert!(!metadata.contains_key("Private"));
}
