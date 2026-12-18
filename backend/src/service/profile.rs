use super::*;
use crate::Backend;
use crate::auth::permissions::ManagementPermissions;
use crate::auth::user::{UserAuthentication, generate_daemon_password, hash_daemon_password};
use crate::service::profile::profile_service_error::{
    AddSshKeyError, DeleteSshKeyError, SetIncognitoError,
};
use crate::utils::name::display_name;
use serde::{Deserialize, Serialize};
use sqlx::query;
use ssh_key::{HashAlg, PublicKey};
use zelus::{define_path_variable, service};

define_path_variable!(key_id "The SSH key ID");

define_error!(profile {
    ssh_key_invalid("Invalid SSH public key" BAD_REQUEST),
    ssh_key_not_found("SSH key not found" NOT_FOUND),
});

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub(crate) struct SshKeyInfo {
    pub(crate) id: i32,
    pub(crate) name: String,
    pub(crate) public_key: String,
}

#[derive(Debug, Serialize, Deserialize, utoipa::ToSchema)]
pub(crate) struct IncognitoUpdate {
    pub(crate) enabled: bool,
}

#[service(path = "/profile", tag = "profile", no_sdk)]
pub(crate) impl ProfileService for Backend {
    /// Lists SSH public keys on the current user's profile.
    #[route("/ssh-keys", method = GET)]
    #[error(db::failure <- [sql:*], auth::unreachable)]
    async fn list_ssh_keys(
        &self,
        #[special] auth: UserAuthentication,
    ) -> Result<Vec<SshKeyInfo>, _> {
        Ok(query!(
            r#"SELECT id, name, public_key FROM user_ssh_keys WHERE "user" = $1 ORDER BY id"#,
            auth.id
        )
        .fetch_all(&*self.database)
        .await?
        .into_iter()
        .map(|row| SshKeyInfo {
            id: row.id,
            name: row.name,
            public_key: row.public_key,
        })
        .collect())
    }

    /// Adds an SSH public key to the current user's profile.
    #[route("/ssh-keys", method = PUT)]
    #[error(profile::ssh_key_invalid, input::name_invalid, db::failure <- [sql:*], auth::unreachable)]
    async fn add_ssh_key(
        &self,
        #[special] auth: UserAuthentication,
        name: String,
        public_key: String,
    ) -> Result<i32, _> {
        let name = display_name(&name).ok_or(AddSshKeyError::InputNameInvalid)?;
        let (public_key, fingerprint) =
            parse_ssh_public_key(&public_key).map_err(|()| AddSshKeyError::ProfileSshKeyInvalid)?;

        let record = query!(
            r#"INSERT INTO user_ssh_keys ("user", name, public_key, fingerprint_sha512)
             VALUES ($1, $2, $3, $4)
             ON CONFLICT ("user", fingerprint_sha512) DO UPDATE SET
                name = EXCLUDED.name,
                public_key = EXCLUDED.public_key
             RETURNING id"#,
            auth.id,
            name,
            public_key,
            fingerprint
        )
        .fetch_one(&*self.database)
        .await?;

        Ok(record.id)
    }

    /// Deletes an SSH public key from the current user's profile.
    #[route("/ssh-keys/{key_id}", method = DELETE)]
    #[error(profile::ssh_key_not_found, db::failure <- [sql:*], auth::unreachable)]
    async fn delete_ssh_key(
        &self,
        #[special] auth: UserAuthentication,
        key_id: i32,
    ) -> Result<(), _> {
        let result = query!(
            r#"DELETE FROM user_ssh_keys WHERE id = $1 AND "user" = $2"#,
            key_id,
            auth.id
        )
        .execute(&*self.database)
        .await?;

        if result.rows_affected() == 0 {
            return Err(DeleteSshKeyError::ProfileSshKeyNotFound);
        }

        Ok(())
    }

    /// Generates a new daemon password for the current user and returns it.
    ///
    /// Only a hash is stored, so the password is shown this one time. Any
    /// previous password stops working.
    #[route("/daemon-password/reroll", method = POST)]
    #[error(db::failure <- [sql:*], auth::unreachable)]
    async fn reroll_daemon_password(
        &self,
        #[special] auth: UserAuthentication,
    ) -> Result<String, _> {
        let password = generate_daemon_password();
        query!(
            "UPDATE users SET daemon_password = $1 WHERE id = $2",
            hash_daemon_password(&password),
            auth.id
        )
        .execute(&*self.database)
        .await?;

        Ok(password)
    }

    /// Turns incognito mode of the current user on or off. While it is on, none of
    /// their actions are written to the activity log.
    ///
    /// # Permissions
    /// Requires [`ManagementPermissions::INCOGNITO`] to turn it on.
    #[route("/incognito", method = PUT)]
    #[error(auth::{permission_denied, unreachable}, db::failure <- [sql:*])]
    async fn set_incognito(
        &self,
        #[special] auth: UserAuthentication,
        update: IncognitoUpdate,
    ) -> Result<(), _> {
        if update.enabled {
            auth.require::<_, _, SetIncognitoError>((), ManagementPermissions::INCOGNITO)?;
        }
        query!(
            "UPDATE users SET incognito = $1 WHERE id = $2",
            update.enabled,
            auth.id
        )
        .execute(&*self.database)
        .await?;
        Ok(())
    }
}

pub(crate) fn parse_ssh_public_key(public_key: &str) -> Result<(String, String), ()> {
    let public_key = PublicKey::from_openssh(public_key).map_err(|_err| ())?;
    let fingerprint = public_key.fingerprint(HashAlg::Sha512);
    let public_key = public_key.to_openssh().map_err(|_err| ())?;

    Ok((public_key, hex::encode(fingerprint.as_bytes())))
}
