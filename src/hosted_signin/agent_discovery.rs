use super::{Broker, METADATA_PATH, TOKEN_TTL, goal_page::escape};
use serde_json::{Value, json};
use url::Url;

pub(super) const ROOT_METADATA: &str = "/.well-known/oauth-protected-resource";
const PURPOSE: &str = "Plan your day and review your week with an agent you authorize. Your records live in your private Planner Space.";
const FIRST_CALL: &str = "planner_daily_context";
const FIRST_CALL_WHY: &str = "reads your plan and tasks for the local date before you make changes";
const RULES: &[&str] = &[
    "After a timeout or unclear error, read the current state before retrying a write. It may already have happened.",
    "The MCP URL ignores unknown query parameters.",
    "A 401 means sign in or renew through OAuth. Follow resource_metadata in the WWW-Authenticate header. A 403 means access is denied.",
    "When a 429 has Retry-After, wait that long before trying again.",
];

pub(super) struct Discovery {
    resource: Url,
    issuer: String,
    scope: &'static str,
    registration: bool,
    renewable: bool,
}

impl Discovery {
    pub(super) fn new(broker: &Broker) -> Self {
        Self {
            resource: broker.resource.clone(),
            issuer: broker.issuer.clone(),
            scope: broker.scope,
            registration: super::dcr::enabled(broker),
            renewable: broker.upstream.mcp_store().is_some(),
        }
    }

    pub(super) fn metadata_url(&self) -> String {
        format!("{}{}", self.issuer, METADATA_PATH)
    }

    fn docs(&self) -> String {
        format!("{}/llms.txt", self.issuer)
    }

    pub(super) fn metadata(&self, planner: bool) -> Value {
        let mut result = json!({
            "resource": self.resource.as_str(), "authorization_servers": [self.issuer],
            "scopes_supported": [self.scope], "bearer_methods_supported": ["header"]
        });
        if planner {
            result["resource_documentation"] = json!(self.docs());
        }
        result
    }

    fn sign_in(&self) -> String {
        let registration = if self.registration {
            format!(
                " Dynamic Client Registration: {}{}.",
                self.issuer,
                super::dcr::PATH
            )
        } else {
            " Use a configured connector.".into()
        };
        format!(
            "OAuth 2.1 with S256 PKCE.{registration} Authorization server metadata: {}/.well-known/oauth-authorization-server.",
            self.issuer
        )
    }

    fn limits(&self) -> String {
        let refresh = if self.renewable {
            " New renewable grants have a 30-day idle window and a 90-day limit from sign-in. Refresh resets the idle window within that limit. Earlier grants retain their original expiry."
        } else {
            ""
        };
        format!(
            "Access tokens last up to {} minutes.{refresh}",
            TOKEN_TTL.as_secs() / 60
        )
    }

    fn facts(&self) -> [(&'static str, String); 5] {
        let (first_call, why) = if self.scope == super::rhythm_agent::SCOPE {
            (FIRST_CALL, FIRST_CALL_WHY)
        } else {
            (
                super::weekly::READ,
                "reads saved weekly reflections for one ISO week",
            )
        };
        [
            ("MCP server", self.resource.to_string()),
            ("Sign-in", self.sign_in()),
            ("Scope", self.scope.to_owned()),
            ("Lifetimes", self.limits()),
            ("First call", format!("{first_call} {why}.")),
        ]
    }

    pub(super) fn llms(&self) -> String {
        let facts = self
            .facts()
            .into_iter()
            .map(|(label, value)| format!("- {label}: {value}\n"))
            .collect::<String>();
        let rules = RULES
            .iter()
            .map(|rule| format!("- {rule}\n"))
            .collect::<String>();
        format!(
            "# Planner\n\n> {PURPOSE}\n\n## For agents\n\n{facts}- Protected-resource metadata: {}{} and {}\n\n## Rules\n\n{rules}",
            self.issuer,
            ROOT_METADATA,
            self.metadata_url()
        )
    }

    pub(super) fn homepage(&self) -> String {
        let facts = self
            .facts()
            .into_iter()
            .map(|(label, value)| format!("<dt>{label}</dt><dd>{}</dd>", escape(&value)))
            .collect::<String>();
        let rules = RULES
            .iter()
            .map(|rule| format!("<li>{}</li>", escape(rule)))
            .collect::<String>();
        format!(
            r#"<section class="card landing-connectors for-agents" aria-labelledby="for-agents-title"><h2 id="for-agents-title">For agents</h2><p>{}</p><dl>{facts}</dl><ul class="for-agents-rules">{rules}</ul><p>Discovery metadata <a href="{ROOT_METADATA}">root</a> · <a href="{METADATA_PATH}">MCP path</a> · <a href="/llms.txt">/llms.txt</a></p></section>"#,
            escape(PURPOSE)
        )
    }

    pub(super) fn instructions(&self) -> String {
        let facts = self
            .facts()
            .into_iter()
            .map(|(label, value)| format!("{label}: {value}"))
            .collect::<Vec<_>>()
            .join("\n");
        format!("Planner: {PURPOSE}\n{facts}\n{}", RULES.join("\n"))
    }
}
