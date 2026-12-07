use std::collections::{HashMap, HashSet};

use rusqlite::{OptionalExtension, Transaction};

use super::{decode_settings, AppError, AppResult, OcSettings, Uuid, SETTINGS};
use crate::storage::profiles::Profile;

/// Import profile dependencies in the same transaction as the profiles. Preserve
/// local logins, including when a backup from another machine uses the same ID.
pub(crate) fn restore(
    tx: &Transaction<'_>,
    incoming: Vec<OcSettings>,
    profiles: &mut [Profile],
    include_unused: bool,
) -> AppResult<()> {
    if incoming.is_empty() {
        return Ok(());
    }
    let raw: Option<String> = tx
        .query_row(
            "SELECT value FROM settings WHERE key = ?1",
            [SETTINGS],
            |r| r.get(0),
        )
        .optional()?;
    let mut existing = decode_settings(raw.as_deref())?;
    let mut remapped = HashMap::new();
    let mut seen = HashSet::new();
    for mut item in incoming {
        if !seen.insert(item.id.clone()) || item.id.is_empty() {
            return Err(AppError::Invalid(
                "Invalid or duplicate VPN endpoint ID in backup.".into(),
            ));
        }
        if !include_unused
            && !profiles
                .iter()
                .any(|p| p.config.vpn_endpoint_id.as_ref() == Some(&item.id))
        {
            continue;
        }
        item.gateway = item.gateway.validate()?;
        if let Some(local) = existing.iter().find(|e| e.id == item.id) {
            if local.gateway == item.gateway && local.require_second == item.require_second {
                continue;
            }
            // The profile being restored belongs to the backed-up gateway.
            if let Some(previous) = existing.iter().find(|e| {
                e.name == item.name
                    && e.gateway == item.gateway
                    && e.require_second == item.require_second
            }) {
                remapped.insert(item.id, previous.id.clone());
                continue;
            }
            let new_id = Uuid::new_v4().to_string();
            remapped.insert(item.id, new_id.clone());
            item.id = new_id;
        }
        item.remember_password = false;
        item.remember_second = false;
        existing.push(item);
    }
    for profile in profiles {
        if let Some(new_id) = profile
            .config
            .vpn_endpoint_id
            .as_ref()
            .and_then(|id| remapped.get(id))
        {
            profile.config.vpn_endpoint_id = Some(new_id.clone());
        }
    }
    tx.execute("INSERT INTO settings (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        rusqlite::params![SETTINGS, serde_json::to_string(&existing)?])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::{profiles::ProfileRepo, settings::SettingsRepo, Database};

    #[test]
    fn restoring_a_link_preserves_local_credentials_and_uses_the_imported_gateway() -> AppResult<()>
    {
        let db = Database::open(":memory:")?;
        SettingsRepo::new(&db).set_raw(SETTINGS, r#"{"gateway":{"endpoint":"https://local.test/","username":"user","group":""},"remember_password":true,"remember_second":false}"#)?;
        let mut imported = super::super::load(&db)?;
        imported[0].gateway.endpoint = "https://remote.test/".into();
        let profile = ProfileRepo::new(&db).create(serde_json::from_value(serde_json::json!({
            "name":"restored", "config": {"host":"ssh.test","vpnEndpointId":"legacy"}
        }))?)?;
        let mut profiles = vec![profile];
        db.with_conn(|conn| {
            let tx = conn.transaction()?;
            restore(&tx, imported, &mut profiles, false)?;
            ProfileRepo::upsert_profile_tx(&tx, &profiles[0])?;
            tx.commit()?;
            Ok(())
        })?;
        let all = super::super::load(&db)?;
        assert_eq!(all.len(), 2);
        assert!(all[0].remember_password);
        assert!(!all[1].remember_password);
        assert_eq!(all[1].gateway.endpoint, "https://remote.test/");
        assert_eq!(
            ProfileRepo::new(&db)
                .get(&profiles[0].id)?
                .config
                .vpn_endpoint_id
                .as_ref(),
            Some(&all[1].id)
        );
        Ok(())
    }
}
