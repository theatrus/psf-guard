//! Tests of a picture's tree and of the edits made on the web: a server
//! with one database and a Studio document saved to it. The picture
//! records no stacks, so nothing here prepares or renders.

use psf_stacking::ids::ProjectId;
use std::sync::Arc;

use axum::extract::{Extension, Path as RoutePath, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};

use super::picture::{self, Draft};
use super::web_edit::{self, Base, EditRequest, SaveRequest, TreeQuery};
use crate::catalog::RouteCatalog;
use crate::test_host::TestCatalog;
use crate::test_host::TestHost;
use psf_guard_api::access::RequestAccess;
use psf_guard_api::error::AppError;
use psf_guard_core::auth_registry::{AccessRole, TokenScope};
use psf_guard_studio_pictures::studio_documents::{
    FileUse, NewDocument, Saved, StudioDocuments, HISTORY_ROLE, SAVED_FROM_WEB,
};
use psf_stacking::ids::DatabaseId;
use psf_studio_core::color::StackColorRole;
use psf_studio_core::studio::{tree_rows, Document, Row, TreeFolds};

struct Server {
    _temp: tempfile::TempDir,
    state: Arc<TestHost>,
    ctx: Arc<TestCatalog>,
}

/// A new picture of H-alpha and OIII, as PSF Studio starts one.
fn document() -> Document {
    psf_studio_core::prepare::new_document("M 27", &[StackColorRole::Ha, StackColorRole::Oiii])
        .unwrap()
}

/// Keeps `bytes` as a file of the store, and returns its hash.
fn put_file(store: &StudioDocuments, bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let sha: String = Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let incoming = store.incoming_file().unwrap();
    std::fs::write(&incoming, bytes).unwrap();
    store.keep_file(&incoming, &sha).unwrap();
    sha
}

async fn body_json(response: Response) -> Value {
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

/// The status a result is answered with.
fn code<T>(result: Result<T, AppError>) -> StatusCode {
    match result {
        Ok(_) => StatusCode::OK,
        Err(error) => error.into_response().status(),
    }
}

impl Server {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let state = Arc::new(TestHost::new_for_test(
            rusqlite::Connection::open_in_memory().unwrap(),
        ));
        state
            .registry
            .set_path(Some(temp.path().join("config.json")));
        let ctx = state.get_database(&DatabaseId::from("test")).unwrap();
        Self {
            _temp: temp,
            state,
            ctx,
        }
    }

    fn documents(&self) -> StudioDocuments {
        picture::documents(self.state.as_ref(), &self.ctx).unwrap()
    }

    /// Saves `document` as a new picture that uses `files`.
    fn save(&self, document: &Document, files: Vec<FileUse>) -> String {
        let new: NewDocument = serde_json::from_value(json!({
            "name": document.name,
            "project_id": 1,
            "target_id": 7,
            "document": serde_json::from_str::<Value>(&document.to_json()).unwrap(),
        }))
        .unwrap();
        let new = NewDocument { files, ..new };
        match self.documents().create(new, "tester", 1_000).unwrap() {
            Saved::Saved(record) => record.id,
            Saved::Conflict(_) => panic!("a new document was a conflict"),
        }
    }

    async fn tree(&self, id: &str, query: TreeQuery) -> Result<Value, AppError> {
        let answer = web_edit::tree_route(
            State(self.state.clone()),
            RouteCatalog(self.ctx.clone()),
            RoutePath((DatabaseId::from("test"), id.to_string())),
            Query(query),
        )
        .await?;
        Ok(body_json(answer.into_response()).await["data"].clone())
    }

    async fn edit(&self, id: &str, base: Base, commands: Vec<Value>) -> Result<Value, AppError> {
        let answer = web_edit::edit_route(
            State(self.state.clone()),
            RouteCatalog(self.ctx.clone()),
            RoutePath((DatabaseId::from("test"), id.to_string())),
            Json(EditRequest { base, commands }),
        )
        .await?;
        Ok(body_json(answer.into_response()).await["data"].clone())
    }

    async fn save_draft(
        &self,
        id: &str,
        draft: &str,
        base_revision: u32,
        user: Option<&str>,
    ) -> Result<Response, AppError> {
        let access = user.map(|name| {
            Extension(RequestAccess {
                role: AccessRole::ReadWrite,
                username: Some(name.to_string()),
                api_token: false,
                scope: TokenScope::All,
                studio_writes: true,
            })
        });
        web_edit::save_route(
            State(self.state.clone()),
            RouteCatalog(self.ctx.clone()),
            access,
            RoutePath((DatabaseId::from("test"), id.to_string())),
            Json(SaveRequest {
                draft: draft.to_string(),
                base_revision,
            }),
        )
        .await
    }
}

fn row<'a>(tree: &'a Value, name: &str) -> &'a Value {
    tree["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["name"] == name)
        .unwrap_or_else(|| panic!("no row {name}"))
}

/// A Linear fit's **Fit to** is offered the inputs of the step's own
/// group, and takes one of them. An input of another group is refused.
#[tokio::test]
async fn a_linear_fit_offers_the_inputs_of_its_group_to_fit_to() {
    let server = Server::new();
    let roles = [
        StackColorRole::Ha,
        StackColorRole::Oiii,
        StackColorRole::Sii,
    ];
    let mut document = psf_studio_core::prepare::new_document("NGC 7000", &roles).unwrap();
    let inputs: Vec<String> = ["ha", "oiii", "sii"].map(String::from).to_vec();
    let gold = psf_studio_core::studio::recipes_for(&inputs)
        .into_iter()
        .find(|recipe| recipe.name == "Narrowband with sulfur in gold")
        .unwrap();
    assert!(document.use_recipe(gold, &inputs));
    let id = server.save(&document, Vec::new());
    let tree = server.tree(&id, TreeQuery::default()).await.unwrap();
    let fit = tree["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["name"] == "Linear fit")
        .unwrap();
    assert_eq!(fit["edit"]["operation"], "Linear fit");
    assert_eq!(
        fit["edit"]["controls"],
        json!([{ "id": "reference", "value": "ha", "choices": ["sii", "ha", "oiii"] }])
    );
    assert_eq!(fit["edit"]["in_studio"], json!([]));
    // A choice that offers a row every value it has sends no list.
    let stretch = tree["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["name"] == "Stretch" && row["input"] == "sii")
        .unwrap();
    assert_eq!(stretch["edit"]["controls"][0]["id"], "model/type");
    assert!(stretch["edit"]["controls"][0].get("choices").is_none());
    let step = fit["edit"]["step"].clone();
    let set = |value: &str| {
        server.edit(
            &id,
            Base::Revision(1),
            vec![json!({
                "command": "set_step_setting", "step": step, "path": "reference", "value": value,
            })],
        )
    };
    let changed = set("oiii").await.unwrap();
    let after = changed["tree"]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["name"] == "Linear fit")
        .unwrap();
    assert_eq!(after["edit"]["controls"][0]["value"], "oiii");
    assert_eq!(code(set("green").await), StatusCode::BAD_REQUEST);
}

/// The tree lists the partial recipes this page can apply, each with the
/// changes it would make to this picture. One that shows stars no tool has
/// taken out is left out, and choosing one changes only what it is for.
#[tokio::test]
async fn the_tree_offers_the_partial_recipes_the_page_can_apply() {
    let server = Server::new();
    let roles = [StackColorRole::Ha, StackColorRole::Oiii];
    let mut document = psf_studio_core::prepare::new_document("NGC 7000", &roles).unwrap();
    let inputs: Vec<String> = ["ha", "oiii"].map(String::from).to_vec();
    let recipe = psf_studio_core::studio::recipes_for(&inputs)
        .into_iter()
        .find(|recipe| recipe.name == "Narrowband")
        .unwrap();
    assert!(document.use_recipe(recipe, &inputs));
    let id = server.save(&document, Vec::new());
    let tree = server.tree(&id, TreeQuery::default()).await.unwrap();
    let names = |tree: &Value| -> Vec<String> {
        tree["partial_recipes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|offered| offered["name"].as_str().unwrap().to_string())
            .collect()
    };
    // The partial recipes that put stars on layers of their own need a
    // star removal tool, which this page cannot run.
    assert_eq!(
        names(&tree),
        ["Synthetic luminance", "Hydrogen as luminance"]
    );
    let hydrogen = &tree["partial_recipes"][1];
    assert_eq!(
        hydrogen["changes"],
        json!([{
            "text": "Adds the part Luminance from Ha above the part Nebula. It sets the lightness of the layers beneath it.",
            "replaces": false,
        }])
    );

    let changed = server
        .edit(
            &id,
            Base::Revision(1),
            vec![json!({ "command": "choose_recipe", "name": "Hydrogen as luminance" })],
        )
        .await
        .unwrap();
    // The picture has it now: it is still listed, with nothing to change.
    assert_eq!(names(&changed["tree"]), names(&tree));
    assert_eq!(changed["tree"]["partial_recipes"][1]["changes"], json!([]));
    assert!(
        changed["tree"]["rows"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["name"] == "Luminance from Ha"),
        "{}",
        changed["tree"]
    );
}

/// The second stretch for a bright core is not offered: the page cannot
/// match it to the picture. A picture that has one is listed as any other.
#[tokio::test]
async fn the_tree_leaves_out_the_second_stretch_for_a_bright_core() {
    let server = Server::new();
    let roles = [
        StackColorRole::Luminance,
        StackColorRole::Red,
        StackColorRole::Green,
        StackColorRole::Blue,
    ];
    let mut document = psf_studio_core::prepare::new_document("M 42", &roles).unwrap();
    let inputs: Vec<String> = ["luminance", "red", "green", "blue"]
        .map(String::from)
        .to_vec();
    let recipe = psf_studio_core::studio::recipes_for(&inputs)
        .into_iter()
        .find(|recipe| recipe.name == "LRGB")
        .unwrap();
    assert!(document.use_recipe(recipe, &inputs));
    assert!(document.clone().add_core_stretch().is_some());
    let id = server.save(&document, Vec::new());
    let tree = server.tree(&id, TreeQuery::default()).await.unwrap();
    let names: Vec<&str> = tree["partial_recipes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|offered| offered["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"Super luminance"), "{names:?}");
    assert!(
        !names.contains(&"Second stretch for a bright core"),
        "{names:?}"
    );
}

/// A Weighted sum's weights are measured until a person chooses to set them
/// by hand. Each line's weight is offered only then, and takes a number
/// from 0 to 1.
#[tokio::test]
async fn a_line_sum_offers_each_line_s_weight_once_they_are_set_by_hand() {
    let server = Server::new();
    let roles = [StackColorRole::Ha, StackColorRole::Oiii];
    let mut document = psf_studio_core::prepare::new_document("NGC 7000", &roles).unwrap();
    let inputs: Vec<String> = ["ha", "oiii"].map(String::from).to_vec();
    let recipe = psf_studio_core::studio::recipes_for(&inputs)
        .into_iter()
        .find(|recipe| recipe.name == "Narrowband with a synthetic luminance")
        .unwrap();
    assert!(document.use_recipe(recipe, &inputs));
    let id = server.save(&document, Vec::new());
    let tree = server.tree(&id, TreeQuery::default()).await.unwrap();
    let step_row = |tree: &Value| -> Value {
        tree["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["edit"]["operation"] == "Weighted sum")
            .unwrap_or_else(|| panic!("no Weighted sum step in {tree}"))
            .clone()
    };
    let row = step_row(&tree);
    assert_eq!(row["input"], "ha@sum");
    let ids = |row: &Value| -> Vec<String> {
        row["edit"]["controls"]
            .as_array()
            .unwrap()
            .iter()
            .map(|control| control["id"].as_str().unwrap().to_string())
            .collect()
    };
    assert_eq!(ids(&row), ["weights"]);
    assert_eq!(row["edit"]["controls"][0]["value"], "measured");
    let step = row["edit"]["step"].clone();
    let set = |base: Base, path: &str, value: Value| {
        server.edit(
            &id,
            base,
            vec![json!({
                "command": "set_step_setting", "step": step, "path": path, "value": value,
            })],
        )
    };
    let changed = set(Base::Revision(1), "weights", json!("manual"))
        .await
        .unwrap();
    let draft = |changed: &Value| Base::Draft(changed["draft"].as_str().unwrap().to_string());
    let row = step_row(&changed["tree"]);
    // The picture has no SII, and its weight is still listed: a weight
    // for a line the picture lacks is not read.
    assert_eq!(ids(&row), ["weights", "ha", "oiii", "sii"]);
    assert_eq!(row["edit"]["controls"][1]["value"], 0.45);
    let changed = set(draft(&changed), "oiii", json!(0.2)).await.unwrap();
    let row = step_row(&changed["tree"]);
    assert_eq!(row["edit"]["controls"][2]["value"], 0.2);
    assert_eq!(
        code(set(draft(&changed), "weights", json!("loudest")).await),
        StatusCode::BAD_REQUEST
    );
}

#[tokio::test]
async fn the_tree_lists_the_rows_the_core_lists_in_its_order() {
    let server = Server::new();
    let document = document();
    let id = server.save(&document, Vec::new());
    let tree = server.tree(&id, TreeQuery::default()).await.unwrap();
    assert_eq!(tree["name"], "M 27");
    assert_eq!(tree["revision"], 1);
    assert_eq!(tree["source"], json!({ "revision": 1 }));
    assert_eq!(tree["saved_by"], "tester");

    // The rows are the core's, every input open, in its order.
    let folds = TreeFolds {
        open_inputs: document.channels().into_iter().collect(),
        stars_folded: false,
    };
    let listed = tree_rows(&document, &Row::Final, &folds);
    let rows = tree["rows"].as_array().unwrap();
    assert_eq!(rows.len(), listed.len());
    for (row, listed) in rows.iter().zip(&listed) {
        assert_eq!(row["row"], serde_json::to_value(&listed.row).unwrap());
        assert_eq!(
            row["section"],
            serde_json::to_value(listed.section).unwrap()
        );
        assert_eq!(row["name"], listed.row.name(&document).unwrap());
        assert_eq!(row["words"], listed.row.words(&document));
        // The place is the one the render route reads.
        let place = super::routes::parse_place(Some(&row["place"].to_string())).unwrap();
        assert_eq!(place, listed.row.place(false));
    }
    assert_eq!(rows[0]["name"], "Final picture");
    assert_eq!(rows[0]["edit"]["picture"]["hdr"], false);
    assert!(rows[0]["edit"]["in_studio"][0]
        .as_str()
        .unwrap()
        .contains("crop"));
    // An input's group ends with its stack, and its steps are in it.
    let last = rows.last().unwrap();
    assert_eq!(last["row"], json!({ "input_stack": "oiii" }));
    assert_eq!(last["input"], "oiii");
    // OIII is nested under the lines' group, so its stack is two deep.
    assert_eq!(last["depth"], 2);

    // A Stretch step has the controls the schema shows for its kind, each
    // with the value the step runs with.
    let stretch = rows
        .iter()
        .find(|row| row["name"] == "Stretch" && row["input"] == "ha")
        .unwrap();
    assert_eq!(stretch["on"], true);
    assert_eq!(stretch["edit"]["operation"], "Stretch");
    let controls = stretch["edit"]["controls"].as_array().unwrap();
    assert_eq!(controls[0]["id"], "model/type");
    let kind = controls[0]["value"].as_str().unwrap();
    assert!(controls[1]["id"].as_str().unwrap().starts_with(kind));
    assert!(controls[1]["value"].is_number());
    // A step of an input has no opacity and no mask.
    assert!(stretch["edit"].get("opacity").is_none());
    assert_eq!(stretch["edit"]["in_studio"], json!([]));

    // A layer has its opacity and its blend.
    let layer = &document.layers()[0];
    let shown = row(&tree, &layer.name);
    assert_eq!(shown["on"], true);
    assert_eq!(shown["edit"]["blend"], layer.blend.to_string());
    assert_eq!(shown["edit"]["layer"], layer.id.to_string());

    // The picture records no stacks, so the server says why the rows have
    // no notes on the tools; the tree is answered all the same.
    assert!(tree["stacks_note"].is_string(), "{tree}");
    assert!(!tree["palettes"].as_array().unwrap().is_empty());

    // What the server cannot answer.
    let unknown = "0a0e0ac0-d7a0-4a79-b361-9ef7086ac5b0";
    assert_eq!(
        code(server.tree(unknown, TreeQuery::default()).await),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        code(server.tree("../x", TreeQuery::default()).await),
        StatusCode::BAD_REQUEST
    );
    let no_revision = TreeQuery {
        revision: Some(9),
        draft: None,
    };
    assert_eq!(
        code(server.tree(&id, no_revision).await),
        StatusCode::NOT_FOUND
    );
    let both = TreeQuery {
        revision: Some(1),
        draft: Some("a".repeat(64)),
    };
    assert_eq!(code(server.tree(&id, both).await), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn an_edit_makes_a_draft_and_says_which_rows_changed() {
    let server = Server::new();
    let document = document();
    let id = server.save(&document, Vec::new());
    let layer = document.layers()[0].clone();

    let edited = server
        .edit(
            &id,
            Base::Revision(1),
            vec![json!({
                "command": "set_layer_opacity", "layer": layer.id, "opacity": 0.4,
            })],
        )
        .await
        .unwrap();
    let draft = edited["draft"].as_str().unwrap().to_string();
    assert_eq!(draft.len(), 64);
    assert_eq!(edited["tree"]["source"], json!({ "draft": draft }));
    // The saved revision is still the first.
    assert_eq!(edited["tree"]["revision"], 1);
    let key = serde_json::to_string(&Row::Layer(layer.id)).unwrap();
    assert_eq!(edited["changed"], json!([key]));
    let shown = row(&edited["tree"], &layer.name);
    assert!((shown["edit"]["opacity"].as_f64().unwrap() - 0.4).abs() < 1e-6);
    // The draft is the one the render and tree routes take.
    assert!(server
        .state
        .jobs
        .stack_previews
        .studio_renders
        .draft(&server.ctx.id, &id, &draft)
        .is_some());
    let tree = server
        .tree(
            &id,
            TreeQuery {
                revision: None,
                draft: Some(draft.clone()),
            },
        )
        .await
        .unwrap();
    assert_eq!(tree["rows"], edited["tree"]["rows"]);

    // A second edit starts from the draft. A step it adds has ids, and
    // the same commands applied to the revision make the same draft.
    let added = server
        .edit(
            &id,
            Base::Draft(draft.clone()),
            vec![json!({ "command": "add_picture_step", "operation": "Tone and color" })],
        )
        .await
        .unwrap();
    let applied = added["commands"][0].clone();
    assert!(applied["step"].is_string() && applied["layer"].is_string());
    let top = &added["tree"]["rows"][1];
    assert_eq!(top["name"], "Tone and color");
    assert_eq!(top["edit"]["removable"], true);
    assert_eq!(top["edit"]["controls"][0]["id"], "exposure");
    let again = server
        .edit(
            &id,
            Base::Revision(1),
            vec![
                json!({ "command": "set_layer_opacity", "layer": layer.id, "opacity": 0.4 }),
                applied,
            ],
        )
        .await
        .unwrap();
    assert_eq!(again["draft"], added["draft"]);

    // A setting out of its range is held to it.
    let step = top["edit"]["step"].clone();
    let held = server
        .edit(
            &id,
            Base::Draft(added["draft"].as_str().unwrap().to_string()),
            vec![json!({
                "command": "set_step_setting", "step": step, "path": "exposure", "value": 99,
            })],
        )
        .await
        .unwrap();
    assert_eq!(held["tree"]["rows"][1]["edit"]["controls"][0]["value"], 3.0);

    // What is refused, with the reason.
    let refused = |commands: Vec<Value>| server.edit(&id, Base::Revision(1), commands);
    for (commands, word) in [
        (vec![json!({ "command": "crop", "angle": 2 })], "PSF Studio"),
        (
            vec![json!({ "command": "set_headroom", "stops": 2 })],
            "Turn on HDR",
        ),
        (
            vec![json!({ "command": "set_layer_blend", "layer": layer.id, "blend": "glow" })],
            "blend mode",
        ),
        (vec![json!({ "command": "set_hdr" })], "set_hdr"),
    ] {
        match refused(commands).await {
            Err(AppError::BadRequest(message)) => assert!(message.contains(word), "{message}"),
            other => panic!("not refused: {:?}", other.map(|_| ())),
        }
    }
    // A refused edit keeps no draft and saves nothing.
    assert_eq!(
        server
            .documents()
            .record(&id)
            .unwrap()
            .unwrap()
            .revisions
            .len(),
        1
    );
    assert_eq!(
        code(server.edit(&id, Base::Revision(4), Vec::new()).await),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        code(
            server
                .edit(&id, Base::Draft("not a hash".into()), Vec::new())
                .await
        ),
        StatusCode::BAD_REQUEST
    );
}

/// A Pixel math step is added here, and its row has the expression, the
/// choices and the templates the picture's inputs can fill. An expression
/// that cannot run is refused with what is wrong.
#[tokio::test]
async fn a_pixel_math_step_is_added_and_written_on_the_page() {
    let server = Server::new();
    let id = server.save(&document(), Vec::new());
    let added = server
        .edit(
            &id,
            Base::Revision(1),
            vec![json!({ "command": "add_picture_step", "operation": "Pixel math" })],
        )
        .await
        .unwrap();
    let top = &added["tree"]["rows"][1];
    assert_eq!(top["name"], "Pixel math");
    assert_eq!(top["edit"]["removable"], true);
    // Nothing of the step's settings is left to PSF Studio: only a mask.
    assert_eq!(
        top["edit"]["in_studio"],
        json!(["A mask is added in PSF Studio."])
    );
    let controls = top["edit"]["controls"].as_array().unwrap();
    let ids: Vec<&str> = controls
        .iter()
        .map(|control| control["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["mode", "rgb", "result"]);
    assert_eq!(controls[1]["value"], "t");
    let templates = top["edit"]["pixel_math_templates"].as_array().unwrap();
    assert!(templates
        .iter()
        .any(|template| template["name"] == "Invert"));
    // A template that names sulfur is not offered: the picture has none.
    assert!(templates
        .iter()
        .all(|template| template["name"] != "Foraxx, SHO"));

    let step = top["edit"]["step"].clone();
    let draft = || Base::Draft(added["draft"].as_str().unwrap().to_string());
    let written = server
        .edit(
            &id,
            draft(),
            vec![json!({
                "command": "set_step_setting", "step": step, "path": "rgb", "value": "t * ~OIII",
            })],
        )
        .await
        .unwrap();
    assert_eq!(
        written["tree"]["rows"][1]["edit"]["controls"][1]["value"],
        "t * ~OIII"
    );
    let inverted = server
        .edit(
            &id,
            draft(),
            vec![json!({
                "command": "use_pixel_math_template", "step": step, "name": "Invert",
            })],
        )
        .await
        .unwrap();
    assert_eq!(
        inverted["tree"]["rows"][1]["edit"]["controls"][1]["value"],
        "~t"
    );
    for (value, word) in [("t * sii", "There is no input `sii`"), ("min(t,", "")] {
        let refused = server
            .edit(
                &id,
                draft(),
                vec![json!({
                    "command": "set_step_setting", "step": step, "path": "rgb", "value": value,
                })],
            )
            .await;
        match refused {
            Err(AppError::BadRequest(message)) => assert!(message.contains(word), "{message}"),
            other => panic!("not refused: {:?}", other.map(|_| ())),
        }
    }
}

#[tokio::test]
async fn a_forgotten_draft_is_not_found_and_can_be_made_again() {
    let server = Server::new();
    let document = document();
    let id = server.save(&document, Vec::new());
    let layer = document.layers()[0].id;
    let command = |opacity: f64| json!({ "command": "set_layer_opacity", "layer": layer, "opacity": opacity });
    let first = server
        .edit(&id, Base::Revision(1), vec![command(0.1)])
        .await
        .unwrap()["draft"]
        .as_str()
        .unwrap()
        .to_string();
    // The server keeps a picture's last few drafts.
    for step in 2..=6 {
        server
            .edit(
                &id,
                Base::Revision(1),
                vec![command(f64::from(step) / 10.0)],
            )
            .await
            .unwrap();
    }
    let forgotten = TreeQuery {
        revision: None,
        draft: Some(first.clone()),
    };
    assert_eq!(
        code(server.tree(&id, forgotten).await),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        code(
            server
                .edit(&id, Base::Draft(first.clone()), Vec::new())
                .await
        ),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        code(server.save_draft(&id, &first, 1, None).await),
        StatusCode::NOT_FOUND
    );
    // The same commands from the revision make the same draft again.
    let again = server
        .edit(&id, Base::Revision(1), vec![command(0.1)])
        .await
        .unwrap();
    assert_eq!(again["draft"], first);
    assert_eq!(
        code(server.save_draft(&id, &first, 1, None).await),
        StatusCode::OK
    );
}

#[tokio::test]
async fn a_save_writes_the_next_revision_with_the_base_revision_s_files() {
    let server = Server::new();
    let document = document();
    let store = server.documents();
    let files = vec![
        FileUse {
            role: HISTORY_ROLE.to_string(),
            sha256: put_file(&store, b"history"),
            name: None,
        },
        FileUse {
            role: "layer".to_string(),
            sha256: put_file(&store, b"a layer's file"),
            name: Some("stars.tif".to_string()),
        },
        FileUse {
            role: "edited".to_string(),
            sha256: put_file(&store, b"an edited file"),
            name: Some("edited.tif".to_string()),
        },
    ];
    let id = server.save(&document, files.clone());
    let layer = document.layers()[0].id;
    let edited = server
        .edit(
            &id,
            Base::Revision(1),
            vec![json!({ "command": "set_layer_opacity", "layer": layer, "opacity": 0.4 })],
        )
        .await
        .unwrap();
    let draft = edited["draft"].as_str().unwrap().to_string();

    let saved = server
        .save_draft(&id, &draft, 1, Some("ada"))
        .await
        .unwrap();
    assert_eq!(saved.status(), StatusCode::OK);
    let record = body_json(saved).await["data"].clone();
    let revisions = record["revisions"].as_array().unwrap();
    assert_eq!(revisions.len(), 2);
    assert_eq!(revisions[1]["revision"], 2);
    assert_eq!(revisions[1]["saved_by"], "ada");
    assert_eq!(revisions[1]["saved_from"], SAVED_FROM_WEB);
    // The files of the revision the edits started from, unchanged.
    assert_eq!(revisions[1]["files"], serde_json::to_value(&files).unwrap());
    // The saved document is the draft's.
    let text = store.revision(&id, 2).unwrap().unwrap();
    let saved_document = Document::from_json(&text).unwrap();
    assert_eq!(saved_document.layers()[0].opacity, 0.4);
    assert_eq!(Draft::new(saved_document).sha, draft);
    // The store collects files no revision uses: these are all kept.
    store.collect_garbage(i64::MAX / 2).unwrap();
    for file in &files {
        assert!(store.has_file(&file.sha256).unwrap(), "{}", file.role);
    }

    // The same save sent again, as after a lost reply, is answered saved.
    let repeated = server
        .save_draft(&id, &draft, 1, Some("ada"))
        .await
        .unwrap();
    assert_eq!(repeated.status(), StatusCode::OK);
    assert_eq!(
        body_json(repeated).await["data"]["revisions"]
            .as_array()
            .unwrap()
            .len(),
        2
    );

    // Another draft from the first revision is a conflict, answered with
    // the record as it is: who saved the newer revision.
    let other = server
        .edit(
            &id,
            Base::Revision(1),
            vec![json!({ "command": "set_layer_opacity", "layer": layer, "opacity": 0.7 })],
        )
        .await
        .unwrap();
    let stale = server
        .save_draft(&id, other["draft"].as_str().unwrap(), 1, Some("grace"))
        .await
        .unwrap();
    assert_eq!(stale.status(), StatusCode::CONFLICT);
    let conflict = body_json(stale).await;
    assert_eq!(conflict["success"], false);
    let current = conflict["data"]["revisions"]
        .as_array()
        .unwrap()
        .last()
        .unwrap();
    assert_eq!(current["revision"], 2);
    assert_eq!(current["saved_by"], "ada");
    assert_eq!(
        server
            .documents()
            .record(&id)
            .unwrap()
            .unwrap()
            .revisions
            .len(),
        2
    );

    // A server without accounts records the save as by this computer.
    let third = server
        .edit(
            &id,
            Base::Revision(2),
            vec![json!({ "command": "set_hdr", "on": true })],
        )
        .await
        .unwrap();
    let saved = server
        .save_draft(&id, third["draft"].as_str().unwrap(), 2, None)
        .await
        .unwrap();
    let record = body_json(saved).await["data"].clone();
    assert_eq!(record["revisions"][2]["saved_by"], "this computer");
    assert_eq!(
        record["revisions"][2]["files"],
        serde_json::to_value(&files).unwrap()
    );
}

/// Where the browser tests' picture is, from the repository root.
/// The fixture, from the repository root.
const E2E_DOCUMENT_PATH: &str = "static/e2e/fixtures/studio-document.json";
/// Set to write the browser tests' picture again.
const WRITE_E2E_DOCUMENT: &str = "PSF_GUARD_WRITE_E2E_STUDIO_DOCUMENT";

/// The picture `static/e2e/studio-picture.spec.ts` saves to its server is
/// a document this build reads, with a layer to change and an input whose
/// steps make the tree long enough to scroll. Rewrite it with
/// `PSF_GUARD_WRITE_E2E_STUDIO_DOCUMENT=1 cargo test -p psf-guard-stack-preview e2e_picture`.
#[test]
fn the_e2e_picture_is_a_document_this_build_reads() {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .join(E2E_DOCUMENT_PATH);
    if std::env::var_os(WRITE_E2E_DOCUMENT).is_some() {
        let (document, _) = psf_studio_core::studio::apply_edits(
            &document(),
            vec![psf_studio_core::studio::EditCommand::AddPictureStep {
                operation: psf_studio_core::studio::step_operations::TONE.to_string(),
                step: None,
                layer: None,
            }],
        )
        .unwrap();
        let mut text = document.to_json();
        text.push('\n');
        std::fs::write(&path, text).unwrap();
        return;
    }
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("{E2E_DOCUMENT_PATH} cannot be read: {error}"));
    let document = Document::from_json(&text).unwrap_or_else(|error| {
        panic!(
            "{E2E_DOCUMENT_PATH} is not a document this build reads: {error}. Rewrite it with \
             {WRITE_E2E_DOCUMENT}=1 cargo test -p psf-guard-stack-preview e2e_picture"
        )
    });
    let rows = web_edit::rows_of(&document, &std::collections::HashMap::new());
    assert_eq!(rows[0].name, "Final picture");
    assert!(rows.iter().any(|row| row.name == "Tone and color"));
    assert!(rows.len() > 12, "{}", rows.len());
    assert!(rows.iter().any(|row| row.edit.blend.is_some()));
}

/// Gives a scratch server real channel stacks and a picture of them, so
/// the picture's page can be tried in a browser. Not run by default. Set:
///
/// - `PSF_GUARD_STUDIO_SCRATCH_STACKS`: a folder of stack files, one for
///   each channel, each with its channel in its FILTER header or its name;
/// - `PSF_GUARD_STUDIO_SCRATCH_STACK_ROOT`: the stack folder of the scratch
///   server's database (`<stacks root>/<database id>`);
/// - `PSF_GUARD_STUDIO_SCRATCH_DATABASE`: that database's id;
/// - `PSF_GUARD_STUDIO_SCRATCH_OUT`: where to write the body to post to
///   `/api/db/<database>/studio-documents`.
///
/// The stacks are copied into the stack folder as project 1's current
/// stacks of target 1. Never point it at a real server's folder.
#[test]
#[ignore = "sets up a scratch server: set PSF_GUARD_STUDIO_SCRATCH_STACKS"]
fn a_scratch_server_is_given_real_stacks_and_a_picture() {
    use super::super::{
        fits_path, latest_path, LatestStackPreviewGroup, LatestStackPreviews, StackSkyOrientation,
        STACK_PREVIEW_CACHE_VERSION,
    };
    let setting = |name: &str| std::env::var(name).ok();
    let (Some(folder), Some(stack_root), Some(database), Some(out)) = (
        setting("PSF_GUARD_STUDIO_SCRATCH_STACKS"),
        setting("PSF_GUARD_STUDIO_SCRATCH_STACK_ROOT"),
        setting("PSF_GUARD_STUDIO_SCRATCH_DATABASE"),
        setting("PSF_GUARD_STUDIO_SCRATCH_OUT"),
    ) else {
        return;
    };
    let stack_root = std::path::PathBuf::from(stack_root);
    let mut files: Vec<std::path::PathBuf> = std::fs::read_dir(&folder)
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "fits")
        })
        .collect();
    files.sort();
    let mut groups = Vec::new();
    let mut roles = Vec::new();
    let mut fingerprints = Vec::new();
    for (at, file) in files.iter().enumerate() {
        let role = psf_studio_core::prepare::channel_of_file(file).unwrap();
        let filter = match role {
            StackColorRole::Red => "R",
            StackColorRole::Green => "G",
            StackColorRole::Blue => "B",
            StackColorRole::Luminance => "L",
            StackColorRole::Ha => "Ha",
            StackColorRole::Oiii => "OIII",
            StackColorRole::Sii => "SII",
        };
        let job_id: String = std::iter::repeat_n((b'a' + at as u8) as char, 64).collect();
        let path = fits_path(&stack_root, &job_id, 0);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::copy(file, &path).unwrap();
        let header = seiza_image_io::read_header(file).unwrap();
        let axis = |key: &str| {
            header
                .cards
                .iter()
                .find(|(name, _)| name == key)
                .and_then(|(_, value)| value.as_i64())
                .unwrap() as usize
        };
        let (width, height) = (axis("NAXIS1"), axis("NAXIS2"));
        let group: LatestStackPreviewGroup = serde_json::from_value(json!({
            "job_id": job_id,
            "artifact_revision": "rev-1",
            "accepted_only": false,
            "created_unix_seconds": 100,
            "cache_version": STACK_PREVIEW_CACHE_VERSION,
            "group": {
                "index": 0,
                "target_id": 1,
                "target_name": "M 27",
                "filter_name": filter,
                "state": "ready",
                "phase": "ready",
                "total_candidates": 2,
                "eligible_frames": 2,
                "quality_excluded": 0,
                "missing_files": 0,
                "processed_frames": 2,
                "accepted_frames": 2,
                "rejected_frames": 0,
                "output_channels": 1,
                "sky_orientation": StackSkyOrientation::source_frame(width, height, "test"),
                "reference_image_id": null,
                "total_exposure_seconds": 120.0,
                "calibration": psf_stacking::calibration::AppliedCalibration::default(),
                "input_images": [],
                "frames": [],
            },
        }))
        .unwrap();
        fingerprints.push(json!({
            "filter_name": filter,
            "job_id": group.job_id,
            "group_index": 0,
            "artifact_revision": group.artifact_revision,
            "width": width,
            "height": height,
        }));
        groups.push(group);
        roles.push(role);
    }
    super::super::stretch::write_json_atomic(
        &latest_path(&stack_root, ProjectId(1)),
        &LatestStackPreviews {
            schema_version: 2,
            database_id: database.as_str().into(),
            project_id: ProjectId(1),
            updated_unix_seconds: 1,
            groups,
        },
    )
    .unwrap();
    let document = psf_studio_core::prepare::new_document("M 27", &roles).unwrap();
    let body = json!({
        "name": "M 27",
        "project_id": 1,
        "target_id": 1,
        "stacks": fingerprints,
        "document": serde_json::from_str::<Value>(&document.to_json()).unwrap(),
    });
    std::fs::write(out, serde_json::to_string(&body).unwrap()).unwrap();
}
