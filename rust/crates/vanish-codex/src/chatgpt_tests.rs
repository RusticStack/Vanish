//! The sign-in against a fake OpenAI on the loopback interface.

use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;

use aws_lc_rs::rsa::{KeyPair, KeySize};
use aws_lc_rs::signature::{KeyPair as _, RSA_PKCS1_SHA256};
use serde_json::json;

use super::*;

/// What the fake token endpoint answers next: status and a body without the id token, plus
/// the claims to sign, if any.
struct Answer {
    status: u16,
    body: Value,
    claims: Option<Value>,
}

#[derive(Default)]
struct Fake {
    answers: Mutex<VecDeque<Answer>>,
    /// Path and form fields of every request.
    requests: Mutex<Vec<(String, HashMap<String, String>)>>,
}

impl Fake {
    fn answer(&self, status: u16, body: Value, claims: Option<Value>) {
        self.answers.lock().unwrap().push_back(Answer {
            status,
            body,
            claims,
        });
    }

    fn requests_to(&self, path: &str) -> Vec<HashMap<String, String>> {
        let requests = self.requests.lock().unwrap();
        let matching = requests.iter().filter(|(found, _)| found == path);
        matching.map(|(_, form)| form.clone()).collect()
    }
}

fn sign(key: &KeyPair, claims: &Value) -> String {
    let header = BASE64URL.encode(json!({ "alg": "RS256", "kid": "k1" }).to_string());
    let mut token = format!("{header}.{}", BASE64URL.encode(claims.to_string()));
    let mut signature = vec![0; key.public_modulus_len()];
    key.sign(
        &RSA_PKCS1_SHA256,
        &SystemRandom::new(),
        token.as_bytes(),
        &mut signature,
    )
    .unwrap();
    let _ = write!(token, ".{}", BASE64URL.encode(signature));
    token
}

fn form_fields(text: &str) -> HashMap<String, String> {
    text.split('&')
        .filter_map(|pair| pair.split_once('='))
        .map(|(key, value)| (percent_decode(key), percent_decode(value)))
        .collect()
}

async fn serve(listener: TcpListener, fake: Arc<Fake>, key: KeyPair) {
    loop {
        let (stream, _) = listener.accept().await.unwrap();
        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        reader.read_line(&mut line).await.unwrap();
        let path = line.split(' ').nth(1).unwrap().to_owned();
        let mut length = 0;
        loop {
            line.clear();
            reader.read_line(&mut line).await.unwrap();
            if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                length = value.trim().parse().unwrap();
            }
            if line.len() <= 2 {
                break;
            }
        }
        let mut body = vec![0; length];
        reader.read_exact(&mut body).await.unwrap();
        let form = form_fields(&String::from_utf8(body).unwrap());
        fake.requests.lock().unwrap().push((path.clone(), form));
        let (status, reply) = match path.as_str() {
            "/jwks" => {
                let public = key.public_key();
                let n = BASE64URL.encode(public.modulus().big_endian_without_leading_zero());
                let e = BASE64URL.encode(public.exponent().big_endian_without_leading_zero());
                (
                    200,
                    json!({ "keys": [{ "kid": "k1", "kty": "RSA", "n": n, "e": e }] }),
                )
            }
            "/revoke" => (200, json!({})),
            _ => {
                let mut answer = fake.answers.lock().unwrap().pop_front().unwrap();
                if let Some(claims) = &answer.claims {
                    answer.body["id_token"] = sign(&key, claims).into();
                }
                (answer.status, answer.body)
            }
        };
        let reply = reply.to_string();
        let response = format!(
            "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
             Connection: close\r\n\r\n{reply}",
            reply.len()
        );
        reader.write_all(response.as_bytes()).await.unwrap();
        reader.shutdown().await.unwrap();
    }
}

struct Setup {
    fake: Arc<Fake>,
    sign_in: ChatGptSignIn,
    issuer: String,
    directory: tempfile::TempDir,
}

async fn setup() -> Setup {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let issuer = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    let fake = Arc::new(Fake::default());
    let key = KeyPair::generate(KeySize::Rsa2048).unwrap();
    tokio::spawn(serve(listener, fake.clone(), key));
    let directory = tempfile::tempdir().unwrap();
    let endpoints = Endpoints {
        issuer: issuer.clone(),
        authorize: format!("{issuer}/authorize"),
        token: format!("{issuer}/token"),
        revoke: format!("{issuer}/revoke"),
        jwks: format!("{issuer}/jwks"),
    };
    let sign_in = ChatGptSignIn::with_endpoints(directory.path(), endpoints).unwrap();
    Setup {
        fake,
        sign_in,
        issuer,
        directory,
    }
}

impl Setup {
    fn claims(&self, nonce: &str, audience: &str, subject: &str) -> Value {
        json!({
            "iss": self.issuer, "aud": audience, "sub": subject, "nonce": nonce,
            "email": "someone@example.com", "exp": Timestamp::now().as_second() + 600,
        })
    }

    fn tokens(access: &str, refresh: &str, expires_in: i64) -> Value {
        json!({
            "access_token": access, "refresh_token": refresh, "token_type": "Bearer",
            "expires_in": expires_in, "scope": SCOPES,
        })
    }

    /// Runs one browser round trip; `claims` gets the attempt's nonce.
    async fn sign_in(
        &self,
        client_id: Option<&str>,
        expires_in: i64,
        claims: impl FnOnce(&str) -> Value,
    ) -> (Result<ChatGptAccount, SignInError>, HashMap<String, String>) {
        let attempt = self.sign_in.begin(client_id).await.unwrap();
        let sent = form_fields(attempt.url().split_once('?').unwrap().1);
        self.fake.answer(
            200,
            Self::tokens("access-1", "refresh-1", expires_in),
            Some(claims(&sent["nonce"])),
        );
        let browser = browse(sent["redirect_uri"].clone(), sent["state"].clone());
        let (account, ()) = tokio::join!(self.sign_in.finish(attempt), browser);
        (account, sent)
    }
}

async fn visit(redirect_uri: &str, target: &str) -> String {
    let address = redirect_uri
        .strip_prefix("http://")
        .unwrap()
        .strip_suffix(CALLBACK_PATH)
        .unwrap();
    let mut stream = TcpStream::connect(address).await.unwrap();
    let request = format!("GET {target} HTTP/1.1\r\nHost: {address}\r\n\r\n");
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).await.unwrap();
    response
}

async fn browse(redirect_uri: String, state: String) {
    // A request that is not this attempt's answer must not end the wait.
    let stray = visit(&redirect_uri, "/auth/callback?code=evil&state=other").await;
    assert!(stray.starts_with("HTTP/1.1 404"), "{stray}");
    let target = format!("{CALLBACK_PATH}?code=the-code&state={state}&client_id=oaiapp_1");
    let answer = visit(&redirect_uri, &target).await;
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
}

#[tokio::test]
async fn registers_the_app_and_stores_protected_tokens() {
    let setup = setup().await;
    let (account, sent) = setup
        .sign_in(None, 3600, |nonce| {
            setup.claims(nonce, "oaiapp_1", "user-1")
        })
        .await;
    let account = account.unwrap();
    assert_eq!(
        account,
        ChatGptAccount {
            client_id: "oaiapp_1".to_owned(),
            email: Some("someone@example.com".to_owned()),
            plan_usage: true,
            signed_in: true,
        }
    );
    assert_eq!(sent["client_id"], "dynamic_agent_client");
    assert_eq!(sent["agent_name_hint"], "vanish");
    assert_eq!(sent["scope"], SCOPES);
    assert_eq!(sent["resource"], RESOURCE);
    assert_eq!(sent["response_type"], "code");
    assert_eq!(sent["code_challenge_method"], "S256");
    assert!(sent["ext_agent_host_id"].starts_with("urn:uuid:"));
    assert!(!sent.contains_key("id_token_hint"));

    let exchange = &setup.fake.requests_to("/token")[0];
    assert_eq!(exchange["grant_type"], "authorization_code");
    assert_eq!(exchange["client_id"], "oaiapp_1");
    assert_eq!(exchange["code"], "the-code");
    assert_eq!(exchange["redirect_uri"], sent["redirect_uri"]);
    let challenge = BASE64URL.encode(digest(&SHA256, exchange["code_verifier"].as_bytes()));
    assert_eq!(sent["code_challenge"], challenge);

    let stored = std::fs::read(setup.directory.path().join("oaiapp_1.account")).unwrap();
    if cfg!(windows) {
        assert!(!String::from_utf8_lossy(&stored).contains("refresh-1"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let path = setup.directory.path().join("oaiapp_1.account");
        let mode = std::fs::metadata(path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    let (token, _) = setup.sign_in.access_token("oaiapp_1").await.unwrap();
    assert_eq!(token, "access-1");
    assert_eq!(setup.fake.requests_to("/token").len(), 1);
}

#[tokio::test]
async fn refreshes_rotates_and_signs_in_again_after_revocation() {
    let setup = setup().await;
    let (account, first) = setup
        .sign_in(None, 1, |nonce| setup.claims(nonce, "oaiapp_1", "user-1"))
        .await;
    account.unwrap();

    setup
        .fake
        .answer(200, Setup::tokens("access-2", "refresh-2", 1), None);
    let (token, _) = setup.sign_in.access_token("oaiapp_1").await.unwrap();
    assert_eq!(token, "access-2");
    let refresh = &setup.fake.requests_to("/token")[1];
    assert_eq!(refresh["grant_type"], "refresh_token");
    assert_eq!(refresh["refresh_token"], "refresh-1");
    assert_eq!(refresh["client_id"], "oaiapp_1");
    assert_eq!(refresh["resource"], RESOURCE);
    assert!(!refresh.contains_key("scope"));

    // A temporary failure keeps the sign-in.
    setup.fake.answer(503, json!({ "detail": "later" }), None);
    let error = setup.sign_in.access_token("oaiapp_1").await.unwrap_err();
    assert!(matches!(error, SignInError::Refused { status: 503, .. }));
    assert!(setup.sign_in.accounts().unwrap()[0].signed_in);

    setup
        .fake
        .answer(400, json!({ "error": "invalid_grant" }), None);
    let error = setup.sign_in.access_token("oaiapp_1").await.unwrap_err();
    assert!(matches!(error, SignInError::SignedOut));
    assert_eq!(
        setup.fake.requests_to("/token")[3]["refresh_token"],
        "refresh-2"
    );
    assert!(!setup.sign_in.accounts().unwrap()[0].signed_in);

    let (account, again) = setup
        .sign_in(Some("oaiapp_1"), 3600, |nonce| {
            setup.claims(nonce, "oaiapp_1", "user-1")
        })
        .await;
    account.unwrap();
    assert_eq!(again["client_id"], "oaiapp_1");
    assert_eq!(again["login_hint"], "someone@example.com");
    assert!(again.contains_key("id_token_hint"));
    assert!(!again.contains_key("agent_name_hint"));
    assert_eq!(again["ext_agent_host_id"], first["ext_agent_host_id"]);

    assert!(setup.sign_in.sign_out("oaiapp_1").await.unwrap());
    let revoke = &setup.fake.requests_to("/revoke")[0];
    assert_eq!(revoke["token"], "refresh-1");
    assert_eq!(revoke["token_type_hint"], "refresh_token");
    assert_eq!(revoke["client_id"], "oaiapp_1");
    assert!(!setup.sign_in.accounts().unwrap()[0].signed_in);
    setup.sign_in.forget("oaiapp_1").unwrap();
    assert!(setup.sign_in.accounts().unwrap().is_empty());
}

#[tokio::test]
async fn rejects_an_id_token_that_is_not_this_attempts() {
    let setup = setup().await;
    type Change = fn(&mut Value);
    let cases: [(Change, &str); 4] = [
        (|claims| claims["nonce"] = "other".into(), "wrong nonce"),
        (|claims| claims["aud"] = "oaiapp_2".into(), "wrong audience"),
        (
            |claims| claims["iss"] = "https://evil".into(),
            "wrong issuer",
        ),
        (|claims| claims["exp"] = 1.into(), "expired id token"),
    ];
    for (change, expected) in cases {
        let (result, _) = setup
            .sign_in(None, 3600, |nonce| {
                let mut claims = setup.claims(nonce, "oaiapp_1", "user-1");
                change(&mut claims);
                claims
            })
            .await;
        assert!(
            matches!(result, Err(SignInError::Invalid(found)) if found == expected),
            "{expected}"
        );
    }
    assert!(setup.sign_in.accounts().unwrap().is_empty());
}

#[test]
fn the_plan_token_reaches_codex_and_nothing_else() {
    let mut launch = Launch::new(".");
    use_chatgpt_plan(&mut launch, "secret-access-token");
    let arguments = launch.arguments().join(" ");
    assert!(arguments.contains("model_provider=\"openai_chatgpt_plan\""));
    assert!(arguments.contains("env_key=\"ACCESS_TOKEN\""));
    assert!(arguments.contains("shell_environment_policy.set.ACCESS_TOKEN=\"\""));
    assert!(!arguments.contains("secret-access-token"));
    assert!(!format!("{launch:?}").contains("secret-access-token"));
    assert!(launch.env.iter().any(|(name, _)| name == "ACCESS_TOKEN"));
}
