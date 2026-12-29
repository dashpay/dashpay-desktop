use zeroize::Zeroizing;

use super::piggy::ACCESS_REFUSED;
use super::store::{AccessToken, Account, Change, PiggySession};
use super::{Context, GiftAccount, GiftSignup, GiftStoredAccount, fail};
use crate::error::AppError;

impl Context<'_> {
    pub async fn account_status(&self) -> Result<GiftAccount, AppError> {
        let book = self.store.read().await?;
        if let Some(pending) = &book.pending {
            return Ok(GiftAccount::CodeSent {
                email: pending.signup.email.clone(),
            });
        }
        let Some(account) = book.active_account() else {
            return Ok(GiftAccount::SignedOut);
        };
        let email = account.signup.email.clone();
        if book.auto_resume && self.resume(account, book.session.as_ref()).await.is_ok() {
            return Ok(GiftAccount::SignedIn { email });
        }
        Ok(GiftAccount::CanSignIn {
            email,
            auto_resume: false,
        })
    }

    pub async fn stored_accounts(&self) -> Result<Vec<GiftStoredAccount>, AppError> {
        let book = self.store.read().await?;
        let active = book.active.as_deref();
        Ok(book
            .accounts
            .iter()
            .map(|a| {
                let id = a.key();
                GiftStoredAccount {
                    active: active == Some(id.as_str()),
                    email: a.signup.email.clone(),
                    id,
                }
            })
            .collect())
    }

    pub async fn signup(
        &self,
        email: &str,
        terms_accepted: bool,
    ) -> Result<GiftAccount, AppError> {
        if !terms_accepted {
            return Err(fail("Accept the PiggyCards terms and conditions first."));
        }
        let signup = GiftSignup::new(email)?;
        let book = self.store.read().await?;
        if book
            .session
            .as_ref()
            .and_then(|session| session.access.live())
            .is_some()
        {
            return Err(fail("Sign out of PiggyCards before changing accounts."));
        }
        self.request_code(signup).await
    }

    async fn request_code(&self, signup: GiftSignup) -> Result<GiftAccount, AppError> {
        let created = self.piggy.signup(&signup.email).await?;
        if created.user_id.trim().is_empty() || created.user_id.len() > 128 {
            return Err(fail("PiggyCards did not return a user ID."));
        }
        let account = Account {
            signup,
            user_id: created.user_id,
            password: created.generated_password,
        };
        if account.password.is_some() {
            self.activate(account).await
        } else {
            self.store.write(&[Change::Pending(Some(&account))]).await?;
            Ok(GiftAccount::CodeSent {
                email: account.signup.email,
            })
        }
    }

    pub async fn verify_email(&self, code: Zeroizing<String>) -> Result<GiftAccount, AppError> {
        let mut pending = (self.store.read().await?.pending)
            .ok_or_else(|| fail("Request an email code first."))?;
        let code = code.trim();
        if !(4..=12).contains(&code.len()) || !code.bytes().all(|b| b.is_ascii_digit()) {
            return Err(fail("Enter the code from your PiggyCards email."));
        }
        pending.password = Some(self.piggy.verify(&pending.signup.email, code).await?);
        self.activate(pending).await
    }

    async fn activate(&self, account: Account) -> Result<GiftAccount, AppError> {
        self.store
            .write(&[
                Change::Account(&account),
                Change::Pending(None),
                Change::Active(Some(account.key())),
                Change::Session(None),
                Change::AutoResume(false),
            ])
            .await?;
        self.finish_sign_in(&account).await
    }

    async fn fetch_token(&self, account: &Account) -> Result<AccessToken, AppError> {
        let (access, expires_in) = self
            .piggy
            .login(&account.user_id, password(account)?)
            .await?;
        Ok(AccessToken::new(access, expires_in, 15))
    }

    async fn resume(
        &self,
        account: &Account,
        session: Option<&PiggySession>,
    ) -> Result<Zeroizing<String>, AppError> {
        if let Some(session) = session
            && let Some(access) = session.access.live()
        {
            self.cards
                .keep_token(self.store.scope(), account.key(), session.access.clone());
            return Ok(access);
        }
        let token = self.fetch_token(account).await?;
        self.remember_access(account, token, true).await
    }

    /// Signs in to the active account, or to `account` (one of this
    /// wallet's stored accounts), which becomes the active one. When
    /// PiggyCards refuses the stored password, it emails a new code instead.
    pub async fn sign_in(&self, account: Option<String>) -> Result<GiftAccount, AppError> {
        let book = self.store.read().await?;
        let key = account
            .or(book.active.clone())
            .ok_or_else(|| fail("Set up a PiggyCards account first."))?;
        let account = book
            .account(&key)
            .ok_or_else(|| fail("Set up a PiggyCards account first."))?;
        match self.finish_sign_in(account).await {
            Err(error) if error.message == ACCESS_REFUSED => {
                self.request_code(account.signup.clone()).await
            }
            result => result,
        }
    }

    async fn finish_sign_in(&self, account: &Account) -> Result<GiftAccount, AppError> {
        let key = account.key();
        let session = PiggySession {
            account: key.clone(),
            access: self.fetch_token(account).await?,
        };
        self.store
            .write(&[
                Change::Pending(None),
                Change::Active(Some(key.clone())),
                Change::AutoResume(true),
                Change::Session(Some(&session)),
            ])
            .await?;
        self.cards.forget_tokens(&self.store.scope());
        self.cards
            .keep_token(self.store.scope(), key, session.access);
        Ok(GiftAccount::SignedIn {
            email: account.signup.email.clone(),
        })
    }

    pub async fn sign_out(&self) -> Result<GiftAccount, AppError> {
        self.cards.forget_tokens(&self.store.scope());
        self.store
            .write(&[
                Change::Pending(None),
                Change::AutoResume(false),
                Change::Session(None),
            ])
            .await?;
        self.account_status().await
    }

    /// The active account and an access token for it.
    pub async fn active_session(&self) -> Result<(Account, Zeroizing<String>), AppError> {
        let book = self.store.read().await?;
        let account = book
            .active_account()
            .filter(|_| book.auto_resume)
            .ok_or_else(|| fail("Sign in to PiggyCards first."))?
            .clone();
        let access = self.resume(&account, book.session.as_ref()).await?;
        Ok((account, access))
    }

    pub async fn read_with_access<T, F, Fut>(&self, read: F) -> Result<T, AppError>
    where
        F: FnMut(Zeroizing<String>) -> Fut,
        Fut: std::future::Future<Output = Result<T, AppError>>,
    {
        let (account, access) = self.active_session().await?;
        self.request_with_renewal(&account, access, true, read).await
    }

    pub async fn request_for_account<T, F, Fut>(&self, account: &Account, request: F) -> Result<T, AppError>
    where
        F: FnMut(Zeroizing<String>) -> Fut,
        Fut: std::future::Future<Output = Result<T, AppError>>,
    {
        let book = self.store.read().await?;
        let active = book.auto_resume && book.active.as_deref() == Some(account.key().as_str());
        let access = if active {
            self.resume(account, book.session.as_ref()).await?
        } else if let Some(access) = self.cards.live_token(&self.store.scope(), &account.key()) {
            access
        } else {
            let token = self.fetch_token(account).await?;
            self.remember_access(account, token, false).await?
        };
        self.request_with_renewal(account, access, active, request).await
    }

    async fn request_with_renewal<T, F, Fut>(
        &self,
        account: &Account,
        access: Zeroizing<String>,
        active: bool,
        mut request: F,
    ) -> Result<T, AppError>
    where
        F: FnMut(Zeroizing<String>) -> Fut,
        Fut: std::future::Future<Output = Result<T, AppError>>,
    {
        let first = request(access).await;
        if !first
            .as_ref()
            .is_err_and(|error| error.message == ACCESS_REFUSED)
        {
            return first;
        }
        self.cards.forget_account_token(&self.store.scope(), &account.key());
        if active {
            self.store.write(&[Change::Session(None)]).await?;
        }
        let token = match self.fetch_token(account).await {
            Ok(token) => token,
            Err(error) => {
                if active && error.message == ACCESS_REFUSED {
                    self.store.write(&[Change::AutoResume(false)]).await?;
                }
                return Err(error);
            }
        };
        let result = request(self.remember_access(account, token, active).await?).await;
        if result
            .as_ref()
            .is_err_and(|error| error.message == ACCESS_REFUSED)
        {
            self.cards.forget_account_token(&self.store.scope(), &account.key());
            if active {
                self.store.write(&[Change::Session(None)]).await?;
            }
        }
        result
    }

    async fn remember_access(
        &self,
        account: &Account,
        token: AccessToken,
        active: bool,
    ) -> Result<Zeroizing<String>, AppError> {
        let access = token.value.clone();
        let session = PiggySession { account: account.key(), access: token };
        if active {
            self.store.write(&[Change::Session(Some(&session))]).await?;
        }
        self.cards.keep_token(self.store.scope(), session.account, session.access);
        Ok(access)
    }
}

fn password(account: &Account) -> Result<&str, AppError> {
    account
        .password
        .as_deref()
        .map(|s| s.as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| fail("Verify your PiggyCards email before signing in."))
}
