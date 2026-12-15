use super::{Account, Accounts, StoredAccount, ACCOUNTS};
use crate::{AppError, Result};
use chrono::{DateTime, TimeDelta, Utc};
use rand::{rngs::SysRng, TryRng};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use uuid::Uuid;
use zeroize::Zeroizing;

const TOKENS: &str = "access_tokens";
const TOKEN_IDS: &str = "access_token_ids";

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Access {
    Desktop,
    Rest { operations: BTreeSet<String> },
    Mcp { tools: BTreeSet<String> },
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct AccessToken {
    pub id: Uuid,
    pub account_id: Uuid,
    pub access: Access,
    pub expires_at: DateTime<Utc>,
}

#[derive(Serialize)]
pub struct IssuedToken {
    pub details: AccessToken,
    pub token: String,
}

pub struct Principal {
    pub account: Account,
    pub token: AccessToken,
}

impl Access {
    fn validate(&self) -> Result<()> {
        let valid = match self {
            Self::Desktop => true,
            Self::Rest { operations } => {
                !operations.is_empty()
                    && operations.iter().all(|name| {
                        name == "compatibility_api" || crate::operations::find(name).is_some()
                    })
            }
            Self::Mcp { tools } => {
                let catalog = crate::tools::catalog();
                !tools.is_empty()
                    && tools
                        .iter()
                        .all(|name| catalog.iter().any(|tool| &tool.name == name))
            }
        };
        if !valid {
            return Err(AppError::new(
                "invalid_token_scope",
                "Select at least one known operation or tool.",
            ));
        }
        Ok(())
    }
}

impl Accounts<'_> {
    pub fn issue_token(
        &self,
        account_id: Uuid,
        access: Access,
        lifetime: TimeDelta,
    ) -> Result<IssuedToken> {
        access.validate()?;
        if lifetime > TimeDelta::days(365) {
            return Err(AppError::new(
                "invalid_token_expiry",
                "Choose an expiry within 365 days.",
            ));
        }
        let now = Utc::now();
        let expires_at = now
            .checked_add_signed(lifetime)
            .filter(|expiry| *expiry > now)
            .ok_or_else(|| {
                AppError::new(
                    "invalid_token_expiry",
                    "Choose a valid future token expiry.",
                )
            })?;
        let mut random = Zeroizing::new([0u8; 32]);
        SysRng.try_fill_bytes(&mut *random).map_err(|_| {
            AppError::new("token_generation", "Could not generate an access token.")
        })?;
        let token = Zeroizing::new(format!("mp_{}", hex::encode(&random[..])));
        let digest = token_digest(&token);
        let details = AccessToken {
            id: Uuid::new_v4(),
            account_id,
            access,
            expires_at,
        };
        self.db.write(|tx| {
            if !tx
                .get::<StoredAccount>(ACCOUNTS, &account_id.to_string())?
                .is_some_and(|record| record.account.enabled)
            {
                return Err(AppError::new(
                    "account_disabled",
                    "The token requires an enabled account.",
                ));
            }
            tx.put(TOKENS, &digest, &details)?;
            tx.put(TOKEN_IDS, &details.id.to_string(), &digest)?;
            tx.set_durable(true);
            Ok(())
        })?;
        Ok(IssuedToken {
            details,
            token: token.to_string(),
        })
    }

    pub fn authorize_token(&self, token: &str) -> Result<Principal> {
        if token.len() != 67
            || !token.starts_with("mp_")
            || !token.as_bytes()[3..].iter().all(u8::is_ascii_hexdigit)
        {
            return Err(invalid_token());
        }
        let token = self
            .db
            .get::<AccessToken>(TOKENS, &token_digest(token))?
            .filter(|token| token.expires_at > Utc::now())
            .ok_or_else(invalid_token)?;
        let account = self
            .get(token.account_id)?
            .filter(|account| account.enabled)
            .ok_or_else(invalid_token)?;
        Ok(Principal { token, account })
    }

    pub fn tokens(&self, account_id: Uuid) -> Result<Vec<AccessToken>> {
        Ok(self
            .db
            .list::<AccessToken>(TOKENS)?
            .into_iter()
            .filter(|token| token.account_id == account_id && token.expires_at > Utc::now())
            .collect())
    }

    pub fn revoke_token(&self, account_id: Uuid, token_id: Uuid) -> Result<()> {
        let id = token_id.to_string();
        self.db.write(|tx| {
            let Some(digest) = tx.get::<String>(TOKEN_IDS, &id)? else {
                return Ok(());
            };
            if let Some(token) = tx.get::<AccessToken>(TOKENS, &digest)? {
                if token.account_id != account_id {
                    return Err(AppError::new(
                        "forbidden",
                        "This token belongs to another account.",
                    ));
                }
                tx.delete(TOKENS, &digest)?;
            }
            tx.delete(TOKEN_IDS, &id)?;
            tx.set_durable(true);
            Ok(())
        })
    }
}

fn invalid_token() -> AppError {
    AppError::new(
        "invalid_token",
        "The access token is missing, expired or invalid.",
    )
}

fn token_digest(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}
