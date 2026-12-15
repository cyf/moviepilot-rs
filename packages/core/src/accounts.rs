use crate::{db::Database, AppError, Result};
use argon2::{
    password_hash::{phc::PasswordHash, PasswordHasher, PasswordVerifier},
    Argon2,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

mod tokens;
pub use tokens::{Access, AccessToken, IssuedToken, Principal};

mod permissions;

const ACCOUNTS: &str = "accounts";
const USERNAMES: &str = "account_usernames";
const BOOTSTRAP: &str = "account_bootstrap";
const ADMIN_CREATED: &str = "admin_created";

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    SuperAdmin,
    Admin,
    Operator,
    Viewer,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Account {
    pub id: Uuid,
    pub username: String,
    pub role: Role,
    pub enabled: bool,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum AccountRequest {
    List,
    Create {
        username: String,
        password: String,
        role: Role,
    },
    SetAccess {
        id: Uuid,
        role: Role,
        enabled: bool,
    },
    Tokens {
        account_id: Uuid,
    },
    IssueToken {
        account_id: Uuid,
        access: Access,
        days: u16,
    },
    RevokeToken {
        account_id: Uuid,
        token_id: Uuid,
    },
}

impl std::fmt::Debug for AccountRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AccountRequest")
    }
}

impl Drop for AccountRequest {
    fn drop(&mut self) {
        if let Self::Create { password, .. } = self {
            zeroize::Zeroize::zeroize(password);
        }
    }
}

#[derive(Deserialize, Serialize)]
struct StoredAccount {
    account: Account,
    password_hash: String,
}

pub struct Accounts<'db> {
    db: &'db Database,
}

impl<'db> Accounts<'db> {
    pub fn new(db: &'db Database) -> Self {
        Self { db }
    }

    pub(crate) fn manage(&self, request: &AccountRequest) -> Result<serde_json::Value> {
        use AccountRequest::*;
        let value = match request {
            List => serde_json::to_value(self.list()?)?,
            Create {
                username,
                password,
                role,
            } => serde_json::to_value(self.create(username, password, *role)?)?,
            SetAccess { id, role, enabled } => {
                serde_json::to_value(self.set_access(*id, *role, *enabled)?)?
            }
            Tokens { account_id } => serde_json::to_value(self.tokens(*account_id)?)?,
            IssueToken {
                account_id,
                access,
                days,
            } if access != &Access::Desktop => serde_json::to_value(self.issue_token(
                *account_id,
                access.clone(),
                chrono::TimeDelta::days((*days).into()),
            )?)?,
            IssueToken { .. } => {
                return Err(AppError::new(
                    "invalid_token_scope",
                    "Sign in to create a desktop session.",
                ))
            }
            RevokeToken {
                account_id,
                token_id,
            } => {
                self.revoke_token(*account_id, *token_id)?;
                serde_json::Value::Null
            }
        };
        Ok(value)
    }

    pub fn initialized(&self) -> Result<bool> {
        Ok(self
            .db
            .get::<bool>(BOOTSTRAP, ADMIN_CREATED)?
            .unwrap_or(false))
    }

    pub fn initialize(&self, username: &str, password: &str) -> Result<Account> {
        self.insert(username, password, Role::SuperAdmin, true)
    }

    pub fn create(&self, username: &str, password: &str, role: Role) -> Result<Account> {
        self.insert(username, password, role, false)
    }

    fn insert(
        &self,
        username: &str,
        password: &str,
        role: Role,
        initializing: bool,
    ) -> Result<Account> {
        let key = username_key(username)?;
        let record = StoredAccount {
            account: Account {
                id: Uuid::new_v4(),
                username: username.to_owned(),
                role,
                enabled: true,
            },
            password_hash: hash_password(password)?,
        };
        let id = record.account.id.to_string();
        self.db.write(|tx| {
            let initialized = tx.get::<bool>(BOOTSTRAP, ADMIN_CREATED)?.unwrap_or(false);
            if initializing && initialized {
                return Err(AppError::new(
                    "already_initialized",
                    "The initial administrator already exists.",
                ));
            }
            if !initializing && !initialized {
                return Err(AppError::new(
                    "setup_required",
                    "Create the initial administrator locally.",
                ));
            }
            if tx.get::<Uuid>(USERNAMES, &key)?.is_some() {
                return Err(AppError::new(
                    "username_exists",
                    "That username is already in use.",
                ));
            }
            tx.put(ACCOUNTS, &id, &record)?;
            tx.put(USERNAMES, &key, &record.account.id)?;
            if initializing {
                tx.put(BOOTSTRAP, ADMIN_CREATED, &true)?;
            }
            tx.set_durable(true);
            Ok(())
        })?;
        Ok(record.account)
    }

    pub fn authenticate(&self, username: &str, password: &str) -> Result<Account> {
        let key = username_key(username).map_err(|_| invalid_login())?;
        if password.len() > 1024 {
            return Err(invalid_login());
        }
        let record = match self.db.get::<Uuid>(USERNAMES, &key)? {
            Some(id) => self.db.get::<StoredAccount>(ACCOUNTS, &id.to_string())?,
            None => None,
        };
        // Verify a real Argon2id hash even when there is no account to match.
        const DUMMY_HASH: &str = "$argon2id$v=19$m=19456,t=2,p=1$AAAAAAAAAAAAAAAAAAAAAA$AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
        let hash = record
            .as_ref()
            .map_or(DUMMY_HASH, |record| &record.password_hash);
        let hash = PasswordHash::new(hash).map_err(|_| invalid_login())?;
        let authenticated = Argon2::default()
            .verify_password(password.as_bytes(), &hash)
            .is_ok();
        record
            .filter(|record| authenticated && record.account.enabled)
            .map(|record| record.account)
            .ok_or_else(invalid_login)
    }

    pub fn get(&self, id: Uuid) -> Result<Option<Account>> {
        Ok(self
            .db
            .get::<StoredAccount>(ACCOUNTS, &id.to_string())?
            .map(|record| record.account))
    }

    pub fn list(&self) -> Result<Vec<Account>> {
        let mut accounts: Vec<_> = self
            .db
            .list::<StoredAccount>(ACCOUNTS)?
            .into_iter()
            .map(|record| record.account)
            .collect();
        accounts.sort_by(|left, right| left.username.cmp(&right.username));
        Ok(accounts)
    }

    pub fn set_access(&self, id: Uuid, role: Role, enabled: bool) -> Result<Account> {
        let id = id.to_string();
        self.db.write(|tx| {
            let mut record = tx
                .get::<StoredAccount>(ACCOUNTS, &id)?
                .ok_or_else(|| AppError::new("account_unknown", "The account does not exist."))?;
            let account = &record.account;
            if account.enabled
                && account.role == Role::SuperAdmin
                && (!enabled || role != Role::SuperAdmin)
            {
                // Read the roster in the same write transaction so concurrent changes
                // cannot disable or demote every super administrator.
                let another = tx
                    .list::<StoredAccount>(ACCOUNTS)?
                    .into_iter()
                    .any(|other| {
                        other.account.id != account.id
                            && other.account.enabled
                            && other.account.role == Role::SuperAdmin
                    });
                if !another {
                    return Err(AppError::new(
                        "last_super_admin",
                        "Keep at least one enabled super administrator.",
                    ));
                }
            }
            record.account.role = role;
            record.account.enabled = enabled;
            tx.put(ACCOUNTS, &id, &record)?;
            tx.set_durable(true);
            Ok(record.account)
        })
    }
}

fn username_key(username: &str) -> Result<String> {
    if username.is_empty()
        || username.len() > 128
        || username
            .chars()
            .any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(AppError::new(
            "username_invalid",
            "Enter a username of at most 128 bytes without whitespace or control characters.",
        ));
    }
    Ok(username.to_lowercase())
}

fn hash_password(password: &str) -> Result<String> {
    if password.chars().count() < 15 || password.len() > 1024 {
        return Err(AppError::new(
            "password_invalid",
            "Use a password of at least 15 characters and at most 1024 bytes.",
        ));
    }
    Argon2::default()
        .hash_password(password.as_bytes())
        .map(|hash| hash.to_string())
        .map_err(|_| AppError::new("password_hash", "Could not protect the account password."))
}

fn invalid_login() -> AppError {
    AppError::new("invalid_login", "The username or password is incorrect.")
}
