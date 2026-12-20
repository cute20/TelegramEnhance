use anyhow::{Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

// One queue per TDLib client, bounded by message count even for large batches.
const MAX_DELETIONS: usize = 65_536;

pub(super) struct AuthState {
    pub stage: &'static str,
    pub account: Option<String>,
    pub name: Option<String>,
    pub connection: &'static str,
    pub hint: Option<&'static str>,
    pub error: Option<String>,
    pub closed: bool,
    pub resend_at: Option<Instant>,
    pub initialized: bool,
    deletions: VecDeque<(i64, i64)>,
}

impl Default for AuthState {
    fn default() -> Self {
        Self {
            stage: "STARTING",
            account: None,
            name: None,
            connection: "DISCONNECTED",
            hint: None,
            error: None,
            closed: false,
            resend_at: None,
            initialized: false,
            deletions: VecDeque::new(),
        }
    }
}

impl AuthState {
    pub fn ready(&self) -> bool {
        self.initialized && self.stage == "READY" && self.account.is_some() && !self.closed
    }

    pub fn deleted_messages(&mut self, event: &Value) {
        // Catch up during startup, before getMe or initialization has finished.
        if !matches!(self.stage, "STARTING" | "READY")
            || event["is_permanent"] != true
            || event["from_cache"] != false
        {
            return;
        }
        let Some(chat) = event["chat_id"].as_i64().filter(|&id| id != 0) else {
            return;
        };
        let Some(ids) = event["message_ids"].as_array() else {
            return;
        };
        for id in ids.iter().filter_map(Value::as_i64).filter(|&id| id > 0) {
            if self.deletions.len() == MAX_DELETIONS {
                self.deletions.pop_front();
            }
            self.deletions.push_back((chat, id));
        }
    }

    pub fn take_deletions(
        &mut self,
        generation: u64,
        expected: &(String, u64),
    ) -> VecDeque<(i64, i64)> {
        if self.ready() && self.account.as_ref() == Some(&expected.0) && generation == expected.1 {
            std::mem::take(&mut self.deletions)
        } else {
            VecDeque::new()
        }
    }

    pub fn update(&mut self, auth: &Value) {
        if self.closed {
            return;
        }
        self.hint = None;
        self.error = None;
        self.resend_at = None;
        self.stage = match auth["@type"].as_str().unwrap_or_default() {
            "authorizationStateWaitTdlibParameters" => "STARTING",
            "authorizationStateWaitPhoneNumber" => "WAIT_PHONE",
            "authorizationStateWaitCode" => {
                let info = &auth["code_info"];
                self.hint = Some(match info["type"]["@type"].as_str().unwrap_or_default() {
                    "authenticationCodeTypeTelegramMessage" => {
                        "请查看其他已登录客户端的 Telegram 官方服务消息。"
                    }
                    "authenticationCodeTypeSms"
                    | "authenticationCodeTypeSmsWord"
                    | "authenticationCodeTypeSmsPhrase" => {
                        "请查看该手机号收到的短信，按短信原文填写。"
                    }
                    "authenticationCodeTypeCall" => "Telegram 将通过语音电话提供验证码。",
                    "authenticationCodeTypeMissedCall" => {
                        "请按 Telegram 要求填写未接来电号码的末尾数字。"
                    }
                    "authenticationCodeTypeFragment" => "请前往 Fragment 查看验证码。",
                    _ => "Telegram 要求使用其他验证方式，请在官方客户端核对登录提示。",
                });
                if info["next_type"]["@type"].is_string() {
                    let seconds = info["timeout"].as_u64().unwrap_or(0);
                    self.resend_at = Instant::now().checked_add(Duration::from_secs(seconds));
                }
                "WAIT_CODE"
            }
            "authorizationStateWaitPassword" => "WAIT_PASSWORD",
            "authorizationStateWaitEmailAddress" => "WAIT_EMAIL",
            "authorizationStateWaitEmailCode" => {
                self.hint = Some("请查看邮箱，填写邮件中的验证码。");
                "WAIT_EMAIL_CODE"
            }
            "authorizationStateWaitOtherDeviceConfirmation" => {
                self.hint = Some("请在已登录的 Telegram 客户端确认。");
                "WAIT_OTHER_DEVICE"
            }
            "authorizationStateWaitRegistration" => {
                self.hint = Some("仅支持已有账号。请断开后检查手机号或在官方客户端注册。");
                "WAIT_REGISTRATION"
            }
            "authorizationStateReady" => "READY",
            "authorizationStateLoggingOut" | "authorizationStateClosing" => "CLOSING",
            "authorizationStateClosed" => {
                self.closed = true;
                self.connection = "DISCONNECTED";
                "DISCONNECTED"
            }
            _ => {
                self.hint = Some("请在 Telegram 官方客户端完成当前验证后重新连接。");
                "ERROR"
            }
        };
        if self.stage != "READY" {
            if self.stage != "STARTING" || self.account.is_some() {
                self.deletions.clear();
            }
            self.name = None;
            self.account = None;
        }
    }

    pub fn set_user(&mut self, user: &Value) {
        if self.stage != "READY" {
            return;
        }
        if let Some(id) = user["id"].as_i64().filter(|id| *id > 0) {
            let account = id.to_string();
            if self.account.as_ref().is_some_and(|old| *old != account) {
                self.deletions.clear();
            }
            self.account = Some(account);
            let name = format!(
                "{} {}",
                user["first_name"].as_str().unwrap_or(""),
                user["last_name"].as_str().unwrap_or("")
            );
            self.name = Some(name.trim().to_owned());
        } else {
            self.stage = "ERROR";
            self.error = Some("无法确认 Telegram 账号，请断开后重新连接。".into());
        }
    }

    pub fn set_connection(&mut self, value: &Value) {
        if self.closed {
            return;
        }
        self.connection = match value["@type"].as_str().unwrap_or_default() {
            "connectionStateReady" => "READY",
            "connectionStateConnecting" => "CONNECTING",
            "connectionStateConnectingToProxy" => "CONNECTING_TO_PROXY",
            "connectionStateUpdating" => "UPDATING",
            "connectionStateWaitingForNetwork" => "WAITING_FOR_NETWORK",
            _ => "DISCONNECTED",
        }
    }

    pub fn retry_resend(&mut self, auth: &Value, backoff: u64) {
        if self.stage == "WAIT_CODE"
            && self.resend_at.is_none()
            && auth["@type"] == "authorizationStateWaitCode"
            && auth["code_info"]["next_type"]["@type"].is_string()
        {
            let seconds = auth["code_info"]["timeout"]
                .as_u64()
                .unwrap_or(0)
                .max(backoff);
            self.resend_at = Instant::now().checked_add(Duration::from_secs(seconds));
        }
    }

    pub fn request(&mut self, input: &Value) -> Result<Value> {
        if input["action"] == "resend" {
            ensure!(
                self.stage == "WAIT_CODE"
                    && self
                        .resend_at
                        .is_some_and(|instant| instant <= Instant::now()),
                "Telegram 暂未允许重发验证码，或前一次重发仍在等待确认。"
            );
            // A new code challenge re-opens this gate, never a client-side timeout.
            self.resend_at = None;
            return Ok(
                json!({"@type":"resendAuthenticationCode","reason":{"@type":"resendCodeReasonUserRequest"}}),
            );
        }
        let text = input["value"].as_str().unwrap_or_default();
        let trimmed = text.trim();
        ensure!(
            !trimmed.is_empty() && text.len() <= 1024,
            "请填写有效的授权信息。"
        );
        Ok(
            match (self.stage, input["kind"].as_str().unwrap_or_default()) {
                ("WAIT_PHONE", "phone") => {
                    ensure!(
                        trimmed
                            .strip_prefix('+')
                            .is_some_and(|s| (6..=16).contains(&s.len())
                                && s.bytes().all(|b| b.is_ascii_digit())),
                        "请填写包含 + 和国家区号的手机号码。"
                    );
                    json!({"@type":"setAuthenticationPhoneNumber","phone_number":trimmed})
                }
                ("WAIT_CODE", "code") => json!({"@type":"checkAuthenticationCode","code":trimmed}),
                ("WAIT_EMAIL", "email") => {
                    json!({"@type":"setAuthenticationEmailAddress","email_address":trimmed})
                }
                ("WAIT_EMAIL_CODE", "emailCode") => {
                    json!({"@type":"checkAuthenticationEmailCode","code":{"@type":"emailAddressAuthenticationCode","code":trimmed}})
                }
                ("WAIT_PASSWORD", "password") => {
                    json!({"@type":"checkAuthenticationPassword","password":text})
                }
                _ => bail!("授权步骤已变化，请根据最新状态继续。"),
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn deleted() -> Value {
        json!({"@type":"updateDeleteMessages","chat_id":-1000000000001i64,
               "message_ids":[1048576,2097152],"is_permanent":true,"from_cache":false})
    }

    #[test]
    fn only_permanent_non_cache_deletions_are_buffered() {
        let mut state = AuthState::default();
        for (key, value) in [
            ("is_permanent", json!(false)),
            ("is_permanent", json!("true")),
            ("from_cache", json!(true)),
            ("from_cache", json!(null)),
            ("chat_id", json!(0)),
            ("message_ids", json!([0, null, -1, "1"])),
        ] {
            let mut event = deleted();
            event[key] = value;
            state.deleted_messages(&event);
        }
        let mut incomplete = deleted();
        incomplete.as_object_mut().unwrap().remove("from_cache");
        state.deleted_messages(&incomplete);
        assert!(state.deletions.is_empty());
        let mut many = deleted();
        many["message_ids"] = json!((1..=MAX_DELETIONS + 1).collect::<Vec<_>>());
        state.deleted_messages(&many);
        assert_eq!(state.deletions.len(), MAX_DELETIONS);
        assert_eq!(state.deletions[0].1, 2);
    }

    #[test]
    fn startup_deletions_can_only_be_drained_once_by_the_ready_generation() {
        let mut state = AuthState::default();
        let session = ("42".to_owned(), 7);
        state.deleted_messages(&deleted());
        state.update(&json!({"@type":"authorizationStateReady"}));
        assert!(state.take_deletions(7, &session).is_empty());
        state.set_user(&json!({"id":42}));
        assert!(state.take_deletions(7, &session).is_empty());
        state.initialized = true;
        assert!(state.take_deletions(8, &session).is_empty());
        assert!(state.take_deletions(7, &("9".into(), 7)).is_empty());
        assert_eq!(
            state.take_deletions(7, &session),
            [(-1000000000001, 1048576), (-1000000000001, 2097152)]
        );
        assert!(state.take_deletions(7, &session).is_empty());
        state.deleted_messages(&deleted());
        state.set_user(&json!({"id":9}));
        assert!(state.take_deletions(7, &("9".into(), 7)).is_empty());
        state.deleted_messages(&deleted());
        state.update(&json!({"@type":"authorizationStateLoggingOut"}));
        state.deleted_messages(&deleted());
        assert!(state.deletions.is_empty());
    }

    #[test]
    fn delivery_redacted_and_resend_gate_is_authoritative() {
        let mut state = AuthState::default();
        let mut event = json!({"@type":"authorizationStateWaitCode","code_info":{"phone_number":"+10000000000","type":{"@type":"authenticationCodeTypeTelegramMessage"},"next_type":{"@type":"authenticationCodeTypeSms"},"timeout":20}});
        state.update(&event);
        let request = json!({"action":"resend"});
        assert!(state.hint.unwrap().contains("官方服务消息"));
        assert!(state.request(&request).is_err());
        event["code_info"]["timeout"] = json!(0);
        state.update(&event);
        assert_eq!(
            state.request(&request).unwrap()["@type"],
            "resendAuthenticationCode"
        );
        assert!(state.request(&request).is_err());
        state.retry_resend(&event, 60);
        assert!(state.resend_at.is_some());
        assert!(state.request(&request).is_err());
        state.update(&json!({"@type":"authorizationStateWaitPassword"}));
        state.retry_resend(&event, 0);
        assert!(state.resend_at.is_none());
        assert!(state.request(&request).is_err());
        assert!(
            state
                .request(&json!({"kind":"code","value":"123"}))
                .is_err()
        );
        assert_eq!(
            state
                .request(&json!({"kind":"password","value":" a "}))
                .unwrap()["password"],
            " a "
        );
    }

    #[test]
    fn late_identity_cannot_revive_a_closed_generation() {
        let mut state = AuthState {
            initialized: true,
            ..Default::default()
        };
        let user = json!({"@type":"user","id":735,"first_name":"Alice"});
        state.update(&json!({"@type":"authorizationStateReady"}));
        assert!(!state.ready());
        state.set_user(&user);
        assert!(state.ready());
        state.update(&json!({"@type":"authorizationStateClosed"}));
        state.set_user(&user);
        state.update(&json!({"@type":"authorizationStateReady"}));
        assert!(!state.ready());
        assert!(state.name.is_none());
    }
}
