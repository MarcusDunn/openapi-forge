//! Security schemes and requirements.

use serde::{Deserialize, Serialize};

use crate::value::ValueRef;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SecurityScheme {
    pub id: String,
    pub kind: SecuritySchemeKind,
    /// OAS §4.27 `description` (CommonMark).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// OAS 3.2 §4.27 `deprecated` flag. Generators should surface this
    /// as a deprecation hint so consumers migrate off the scheme.
    #[serde(default, skip_serializing_if = "crate::is_false")]
    pub deprecated: bool,
    /// `x-*` extensions declared on the security scheme object. Compound
    /// extensions drop with `parser/W-EXTENSION-DROPPED`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extensions: Vec<(String, ValueRef)>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum SecuritySchemeKind {
    ApiKey(ApiKeyScheme),
    HttpBasic,
    HttpBearer {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        bearer_format: Option<String>,
    },
    /// An `http` scheme other than `basic` or `bearer`, for example
    /// `DPoP` (RFC 9449) or `Digest`. `scheme` keeps the name as the
    /// document spells it. HTTP scheme names are case-insensitive
    /// (RFC 9110 §11.1), so compare with `eq_ignore_ascii_case`. The
    /// generator decides how to supply the credentials.
    HttpOther {
        scheme: String,
    },
    /// OAS 3.0+ `mutualTLS` — client-cert auth (mTLS). The IR carries
    /// the declaration; certificate provisioning is out of scope and
    /// left to the consumer's transport configuration.
    MutualTls,
    Oauth2(OAuth2Scheme),
    OpenIdConnect {
        url: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ApiKeyScheme {
    pub name: String,
    pub location: ApiKeyLocation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ApiKeyLocation {
    Header,
    Query,
    Cookie,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OAuth2Scheme {
    pub flows: Vec<OAuth2Flow>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OAuth2Flow {
    pub kind: OAuth2FlowKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authorization_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_url: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scopes: Vec<(String, String)>,
    /// `x-*` extensions declared on the OAuth2 flow object. Compound
    /// extensions drop with `parser/W-EXTENSION-DROPPED`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extensions: Vec<(String, ValueRef)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum OAuth2FlowKind {
    Implicit,
    Password,
    ClientCredentials,
    AuthorizationCode,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SecurityRequirement {
    pub scheme_id: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scopes: Vec<String>,
}

/// One entry of an operation's `security` list. The entries are
/// alternatives: a request must satisfy one of them.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SecurityAlternative {
    /// The request must satisfy all of these schemes together. An empty
    /// list means that the operation accepts a request without a credential.
    pub schemes: Vec<SecurityRequirement>,
}
