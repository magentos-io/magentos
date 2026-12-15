//! The HTTP API: the routes the server registers and the operations catalog
//! the clients share.
//!
//! Axum cannot list its own routes and there is no OpenAPI document, so the
//! routes are read from the `.route("path", get(handler).post(handler))`
//! calls of the router files. The operations are the `Spec` constants of
//! `magentos-ops`. The catalog records neither a method nor a path, so the
//! two are shown side by side, never joined by a guess.

use std::{collections::BTreeMap, fs, path::Path};

use serde_json::{Map, json};

use super::{
    annotations::Annotations,
    events::{production, string_constant},
    model::{Group, Layout, Model, Node, View, Warning},
};

/// The id of the view, which nodes name.
pub const VIEW: &str = "api";

const OPERATIONS: &str = "operations";

/// The router files, from the workspace root. Each registers routes, and
/// the first nests `v1`.
const ROOT_ROUTER: &str = "crates/server/magentos-api/src/routes/mod.rs";
const V1_ROUTER: &str = "crates/server/magentos-api/src/routes/v1/mod.rs";
const GIT_ROUTER: &str = "crates/server/magentos-api/src/git/mod.rs";
const OPERATIONS_SOURCE: &str = "crates/front-ends/magentos-ops/src/lib.rs";
const CAPABILITIES_SOURCE: &str = "crates/core/magentos-contracts/src/session.rs";

const VERBS: [&str; 8] = [
    "get", "post", "put", "patch", "delete", "head", "options", "any",
];

#[derive(Debug, PartialEq, Eq)]
pub struct Route {
    /// With the prefix of the router that registers it.
    pub path: String,
    pub methods: Vec<Method>,
    /// Whether the router that registers it runs the `authenticate` layer.
    pub authenticated: bool,
    /// Its lane: the first segment of the path inside the router's prefix.
    pub resource: String,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Method {
    /// `GET`, `POST`, ... or `ANY`.
    pub verb: String,
    /// The handler as written: `tasks::get::handler`.
    pub handler: String,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Operation {
    /// The constant: `RELEASE_TASK`.
    pub name: String,
    pub id: String,
    pub title: String,
    /// The capability string, or the path as written when it cannot be resolved.
    pub capability: String,
    pub danger: String,
    pub intervention: bool,
}

/// The index of the `)` that closes the `(` at `open`, skipping string literals.
fn balanced(text: &str, open: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut chars = text.char_indices().skip_while(|(at, _)| *at < open);
    while let Some((at, c)) = chars.next() {
        match c {
            '"' => {
                // A string literal, with its escapes.
                while let Some((_, inner)) = chars.next() {
                    match inner {
                        '\\' => {
                            chars.next();
                        }
                        '"' => break,
                        _ => {}
                    }
                }
            }
            '(' => depth += 1,
            ')' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(at);
                }
            }
            _ => {}
        }
    }
    None
}

/// The text between the parentheses of every `.name(...)` call.
fn calls<'a>(text: &'a str, name: &str) -> Vec<&'a str> {
    let opening = format!(".{name}(");
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(at) = text[from..].find(&opening) {
        let open = from + at + opening.len() - 1;
        let Some(close) = balanced(text, open) else {
            break;
        };
        found.push(&text[open + 1..close]);
        from = close;
    }
    found
}

/// `a, b(c, d)` as `["a", "b(c, d)"]`: the arguments split at the commas that
/// sit outside parentheses and strings.
fn split_arguments(arguments: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut start = 0;
    let mut in_string = false;
    let mut escaped = false;
    for (at, c) in arguments.char_indices() {
        if in_string {
            match (escaped, c) {
                (true, _) => escaped = false,
                (false, '\\') => escaped = true,
                (false, '"') => in_string = false,
                _ => {}
            }
            continue;
        }
        match c {
            '"' => in_string = true,
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                parts.push(arguments[start..at].trim());
                start = at + 1;
            }
            _ => {}
        }
    }
    let last = arguments[start..].trim();
    if !last.is_empty() {
        parts.push(last);
    }
    parts
}

/// `get(a::b).post(c)` as the handlers it registers.
fn methods(chain: &str) -> Vec<Method> {
    let mut found = Vec::new();
    let mut at = 0;
    while at < chain.len() {
        let rest = &chain[at..];
        let Some(start) = rest.find(|c: char| c.is_ascii_alphabetic() || c == '_') else {
            break;
        };
        let word_start = at + start;
        let word_len = chain[word_start..]
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .unwrap_or(chain.len() - word_start);
        let word = &chain[word_start..word_start + word_len];
        let after = word_start + word_len;
        if chain[after..].starts_with('(') {
            let Some(close) = balanced(chain, after) else {
                break;
            };
            if VERBS.contains(&word) {
                found.push(Method {
                    verb: word.to_ascii_uppercase(),
                    handler: chain[after + 1..close]
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" "),
                });
            }
            at = close + 1;
        } else {
            at = after;
        }
    }
    found
}

/// The routes a router file registers, each under `prefix`.
pub fn routes(text: &str, prefix: &str) -> Vec<Route> {
    let text = production(text);
    // The layer that checks the token, not a word in a comment about it.
    let authenticated = ["route_layer", "layer"].iter().any(|layer| {
        calls(text, layer)
            .iter()
            .any(|call| call.contains("authenticate"))
    });
    calls(text, "route")
        .into_iter()
        .filter_map(|arguments| {
            let parts = split_arguments(arguments);
            let [path, chain] = parts.as_slice() else {
                return None;
            };
            let path = path.trim_matches('"');
            let path = format!("{prefix}{path}");
            Some(Route {
                resource: resource(&path, prefix),
                path,
                methods: methods(chain),
                authenticated,
            })
        })
        .collect()
}

/// The prefix a router nests another module under: `.nest("/v1", v1::router(..))`.
pub fn nest_prefix(text: &str, module: &str) -> Option<String> {
    calls(production(text), "nest")
        .into_iter()
        .find_map(|arguments| {
            let parts = split_arguments(arguments);
            let [prefix, router] = parts.as_slice() else {
                return None;
            };
            router
                .starts_with(&format!("{module}::"))
                .then(|| prefix.trim_matches('"').to_owned())
        })
}

/// The `Spec` constants of the operations catalog.
pub fn operations(text: &str, capabilities: &str) -> Vec<Operation> {
    let text = production(text);
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(at) = text[from..].find(": Spec = Spec {") {
        let at = from + at;
        let name = text[..at]
            .rsplit("const ")
            .next()
            .unwrap_or_default()
            .trim()
            .to_owned();
        let body_start = at + ": Spec = Spec {".len();
        let body_end = text[body_start..]
            .find('}')
            .map_or(text.len(), |end| body_start + end);
        let body = &text[body_start..body_end];
        let field = |key: &str| -> Option<String> {
            body.lines().find_map(|line| {
                let value = line.trim().strip_prefix(key)?.strip_prefix(':')?;
                Some(value.trim().trim_end_matches(',').trim().to_owned())
            })
        };
        let capability = field("capability").unwrap_or_default();
        let last = capability
            .rsplit("::")
            .next()
            .unwrap_or(&capability)
            .to_owned();
        found.push(Operation {
            name,
            id: field("id").unwrap_or_default().trim_matches('"').to_owned(),
            title: field("title")
                .unwrap_or_default()
                .trim_matches('"')
                .to_owned(),
            capability: string_constant(capabilities, &last).unwrap_or(capability),
            danger: field("danger")
                .unwrap_or_default()
                .rsplit("::")
                .next()
                .unwrap_or_default()
                .to_owned(),
            intervention: field("intervention").as_deref() == Some("true"),
        });
        from = body_end;
    }
    found
}

/// The lane of a route: the first segment of the path inside its prefix.
fn resource(route_path: &str, prefix: &str) -> String {
    let inside = route_path.strip_prefix(prefix).unwrap_or(route_path);
    let first = inside
        .trim_start_matches('/')
        .split('/')
        .next()
        .unwrap_or_default();
    match first {
        "healthz" | "readyz" => "health".to_owned(),
        "" => "root".to_owned(),
        other => other.to_owned(),
    }
}

/// Reads the routers and the operations catalog under `root`.
pub fn load(root: &Path) -> Result<(Vec<Route>, Vec<Operation>), String> {
    let read = |path: &str| {
        fs::read_to_string(root.join(path)).map_err(|error| format!("cannot read {path}: {error}"))
    };
    let root_router = read(ROOT_ROUTER)?;
    let v1_prefix = nest_prefix(&root_router, "v1")
        .ok_or_else(|| format!("{ROOT_ROUTER} no longer nests v1::router"))?;
    let mut found: Vec<Route> = Vec::new();
    for (text, prefix) in [
        (root_router, String::new()),
        (read(V1_ROUTER)?, v1_prefix.clone()),
        (read(GIT_ROUTER)?, String::new()),
    ] {
        found.extend(routes(&text, &prefix));
    }
    let operations = operations(&read(OPERATIONS_SOURCE)?, &read(CAPABILITIES_SOURCE)?);
    Ok((found, operations))
}

/// Adds the API view to `model`.
pub fn add(
    model: &mut Model,
    routes: &[Route],
    operations: &[Operation],
    notes: &Annotations,
) -> Vec<Warning> {
    let mut warnings = Vec::new();
    let mut lanes: BTreeMap<&str, usize> = BTreeMap::new();
    for route in routes {
        *lanes.entry(route.resource.as_str()).or_default() += 1;
        let mut props = Map::new();
        props.insert(
            "methods".to_owned(),
            json!(
                route
                    .methods
                    .iter()
                    .map(|method| json!({"method": method.verb, "handler": method.handler}))
                    .collect::<Vec<_>>()
            ),
        );
        if route.authenticated {
            props.insert("guard".to_owned(), json!("authenticate: an access token"));
        }
        model.nodes.push(Node {
            id: format!("route:{}", route.path),
            kind: "route".to_owned(),
            view: VIEW.to_owned(),
            group: route.resource.clone(),
            label: route.path.clone(),
            summary: None,
            doc: None,
            props,
        });
    }
    for operation in operations {
        let mut props = Map::new();
        props.insert("id".to_owned(), json!(operation.id));
        props.insert("capability".to_owned(), json!(operation.capability));
        props.insert("danger".to_owned(), json!(operation.danger));
        props.insert("intervention".to_owned(), json!(operation.intervention));
        props.insert("constant".to_owned(), json!(operation.name));
        model.nodes.push(Node {
            id: format!("operation:{}", operation.id),
            kind: "operation".to_owned(),
            view: VIEW.to_owned(),
            group: OPERATIONS.to_owned(),
            label: operation.title.clone(),
            summary: None,
            doc: None,
            props,
        });
    }
    if routes.is_empty() {
        warnings.push(Warning::new(
            "extractor",
            "api",
            "no `.route(...)` call was found",
        ));
    }
    for name in notes
        .api
        .keys()
        .filter(|name| !lanes.contains_key(name.as_str()))
    {
        warnings.push(Warning::new(
            "stale-annotation",
            format!("api:{name}"),
            "the note describes a resource no route starts with",
        ));
    }

    let mut groups: Vec<Group> = lanes
        .iter()
        .map(|(lane, count)| Group {
            id: (*lane).to_owned(),
            label: format!("{lane} ({count})"),
            summary: notes.api.get(*lane).map(|note| note.summary.clone()),
        })
        .collect();
    groups.push(Group {
        id: OPERATIONS.to_owned(),
        label: format!("Operations ({})", operations.len()),
        summary: Some(
            "The catalog the CLI and the console share: the capability each needs and how dangerous it is. It records no method or path, so it is not joined to the routes."
                .to_owned(),
        ),
    });
    model.views.push(View {
        id: VIEW.to_owned(),
        title: "API".to_owned(),
        summary: format!(
            "{} routes, by resource, and the operations catalog. Read from the router files: a route written another way is not seen.",
            routes.len()
        ),
        layout: Layout::List,
        groups,
    });
    warnings
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROUTER: &str = r#"
use axum::routing::get;
pub(crate) fn router(state: AppState) -> Router<AppState> {
    Router::new()
        .route(
            "/connections",
            post(connections::create::handler).get(connections::list::handler),
        )
        .route("/groups/{group_id}/move", post(catalog::move_group))
        .route(
            "/groups/{group_id}/members/{user_id}",
            put(groups::members::add).delete(groups::members::remove),
        )
        .route("/odd", get(handler.layer(from_fn(a, b))).post(other))
        .route_layer(from_fn_with_state(state, authenticate))
}
#[cfg(test)]
mod tests {
    fn t() { Router::new().route("/only-in-tests", get(x)); }
}
"#;

    #[test]
    fn reads_paths_and_the_handlers_each_method_runs() {
        let routes = routes(ROUTER, "/v1");
        let paths: Vec<_> = routes.iter().map(|r| r.path.as_str()).collect();
        assert_eq!(
            paths,
            [
                "/v1/connections",
                "/v1/groups/{group_id}/move",
                "/v1/groups/{group_id}/members/{user_id}",
                "/v1/odd"
            ]
        );
        let verbs = |route: &Route| -> Vec<String> {
            route
                .methods
                .iter()
                .map(|m| format!("{} {}", m.verb, m.handler))
                .collect()
        };
        assert_eq!(
            verbs(&routes[0]),
            [
                "POST connections::create::handler",
                "GET connections::list::handler"
            ]
        );
        assert_eq!(
            verbs(&routes[2]),
            ["PUT groups::members::add", "DELETE groups::members::remove"]
        );
        // A call inside a handler's expression is not another method.
        assert_eq!(
            verbs(&routes[3]),
            ["GET handler.layer(from_fn(a, b))", "POST other"]
        );
        assert!(routes.iter().all(|route| route.authenticated));
    }

    #[test]
    fn a_route_in_unit_tests_is_not_one() {
        assert!(
            routes(ROUTER, "")
                .iter()
                .all(|r| r.path != "/only-in-tests")
        );
    }

    #[test]
    fn a_router_without_the_layer_is_not_authenticated() {
        let routes = routes("Router::new().route(\"/healthz\", get(health))", "");
        assert!(!routes[0].authenticated);
    }

    #[test]
    fn finds_the_prefix_a_router_is_nested_under() {
        let text = "Router::new().route(\"/healthz\", get(h)).nest(\"/v1\", v1::router(state.clone())).nest(\"/x\", other::router())";
        assert_eq!(nest_prefix(text, "v1").as_deref(), Some("/v1"));
        assert_eq!(nest_prefix(text, "other").as_deref(), Some("/x"));
        assert_eq!(nest_prefix(text, "missing"), None);
    }

    #[test]
    fn paths_with_commas_and_braces_do_not_split_the_arguments() {
        let routes = routes("Router::new().route(\"/a/{b},{c}\", get(x))", "");
        assert_eq!(routes[0].path, "/a/{b},{c}");
    }

    #[test]
    fn groups_a_path_by_its_resource() {
        assert_eq!(resource("/v1/tasks/{id}", "/v1"), "tasks");
        assert_eq!(resource("/healthz", ""), "health");
        assert_eq!(resource("/identity/{*path}", ""), "identity");
        assert_eq!(resource("/", ""), "root");
    }

    #[test]
    fn reads_the_operation_specs_and_resolves_their_capability() {
        let source = "\
/// Releases a lease.
pub const RELEASE_TASK: Spec = Spec {
    id: \"io.magentos.task.release\",
    title: \"Release lease\",
    capability: capability::TASK_RELEASE_ANY,
    danger: Danger::Confirm,
    intervention: true,
};
pub const SET_TAG: Spec = Spec {
    id: \"io.magentos.tag.set\",
    title: \"Set tag\",
    capability: capability::UNKNOWN,
    danger: Danger::None,
    intervention: false,
};
";
        let capabilities = "pub const TASK_RELEASE_ANY: &str = \"io.magentos.task.release_any\";\n";
        let operations = operations(source, capabilities);
        assert_eq!(operations.len(), 2);
        assert_eq!(operations[0].name, "RELEASE_TASK");
        assert_eq!(operations[0].id, "io.magentos.task.release");
        assert_eq!(operations[0].title, "Release lease");
        assert_eq!(operations[0].capability, "io.magentos.task.release_any");
        assert_eq!(operations[0].danger, "Confirm");
        assert!(operations[0].intervention);
        // What it cannot resolve it shows as written.
        assert_eq!(operations[1].capability, "capability::UNKNOWN");
        assert!(!operations[1].intervention);
    }

    #[test]
    fn warns_about_a_note_for_a_resource_that_is_gone() {
        let routes = vec![Route {
            path: "/v1/tasks".to_owned(),
            methods: Vec::new(),
            authenticated: true,
            resource: "tasks".to_owned(),
        }];
        let notes: Annotations =
            toml::from_str("[api.tasks]\nsummary = \"s\"\n[api.gone]\nsummary = \"s\"\n").unwrap();
        let mut model = Model::new();
        let warnings = add(&mut model, &routes, &[], &notes);
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].subject, "api:gone");
    }

    #[test]
    fn reads_the_real_routers_and_catalog() {
        let root = crate::workspace_root();
        let (routes, operations) = load(&root).expect("routers read");
        assert!(routes.len() >= 60, "{} routes", routes.len());
        let find = |path: &str| routes.iter().find(|route| route.path == path);
        let healthz = find("/healthz").expect("health route");
        assert!(!healthz.authenticated);
        assert_eq!(healthz.resource, "health");
        let connections = find("/v1/connections").expect("connections route");
        assert!(connections.authenticated);
        assert_eq!(connections.resource, "connections");
        assert!(connections.methods.iter().any(|m| m.verb == "POST"));
        assert!(
            routes.iter().all(|route| !route.methods.is_empty()),
            "a route with no method"
        );
        assert!(operations.len() >= 20, "{} operations", operations.len());
        assert!(
            operations
                .iter()
                .all(|op| op.capability.starts_with("io.magentos.")),
            "an unresolved capability: {operations:?}"
        );
    }
}
