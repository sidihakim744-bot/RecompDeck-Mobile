//! Keeping secrets safe. On Windows each kind of secret is kept by Windows' Credential
//! Manager under its own target (`RecompDeck/<slot>`), for this Windows user only, and the
//! file that mentions it just says so: "credential-manager:<slot>". Clearing one slot (for
//! example the debrid key) therefore never clears another (the sign-in token). Elsewhere
//! the file a secret is in is readable by its owner only, and nothing is sealed here.

/// The slot the sign-in token has always used: the old functions below are its aliases, so
/// existing callers (the cloud sign-in) keep working unchanged.
pub const ACCOUNT_SLOT: &str = "account";

/// What older files say instead of a slot: before slots, every sealed secret shared the one
/// Credential Manager entry written for the sign-in token.
const LEGACY_SENTINEL: &str = "credential-manager";

/// The stored sentinel for one slot.
fn sentinel_for(slot: &str) -> String {
    format!("credential-manager:{slot}")
}

/// The full Credential Manager target a stored value is read from for `slot`, or None when
/// the stored value is not a sealed secret for that slot. The legacy sentinel is accepted
/// only for the account slot: it names the entry the sign-in token was always kept in, so
/// reading any other slot from it would hand back the account token (or the other way round).
pub fn cred_target_for(slot: &str, sealed: &str) -> Option<String> {
    if sealed == sentinel_for(slot) {
        return Some(format!("RecompDeck/{slot}"));
    }
    if sealed == LEGACY_SENTINEL && slot == ACCOUNT_SLOT {
        return Some(format!("RecompDeck/{slot}"));
    }
    None
}

/// Puts a secret away in `slot`: what the file keeps instead of it. None: it couldn't be
/// (it's then kept as it is, in a file only this user can read).
pub fn seal_in(slot: &str, plain: &str) -> Option<String> {
    #[cfg(windows)]
    {
        crate::win::cred_write_at(&format!("RecompDeck/{slot}"), plain).then(|| sentinel_for(slot))
    }
    #[cfg(not(windows))]
    {
        let _ = (slot, plain);
        None
    }
}

/// The secret kept in `slot`.
pub fn open_in(slot: &str, sealed: &str) -> Option<String> {
    #[cfg(windows)]
    {
        let target = cred_target_for(slot, sealed)?;
        crate::win::cred_read_at(&target)
    }
    #[cfg(not(windows))]
    {
        let _ = (slot, sealed);
        None
    }
}

/// Forgets the secret kept in `slot` only; other slots are untouched.
pub fn forget_in(slot: &str) {
    #[cfg(windows)]
    crate::win::cred_delete_at(&format!("RecompDeck/{slot}"));
    #[cfg(not(windows))]
    let _ = slot;
}

/// The sign-in token, sealed in the account slot (see `seal_in`).
pub fn seal(plain: &str) -> Option<String> {
    seal_in(ACCOUNT_SLOT, plain)
}

/// The sign-in token again.
pub fn open(sealed: &str) -> Option<String> {
    open_in(ACCOUNT_SLOT, sealed)
}

/// Signed out: the token kept by Windows goes too.
pub fn forget() {
    forget_in(ACCOUNT_SLOT);
}

/// Writes a file only its owner can read (on Windows the folder's own permissions already do that).
pub fn write_private(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(path)?;
        f.write_all(bytes)?;
        // A file made before this keeps its old permissions: set them too.
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
    }
    #[cfg(not(unix))]
    {
        std::fs::write(path, bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slot_reads_its_own_sentinel() {
        assert_eq!(cred_target_for("debrid", "credential-manager:debrid").as_deref(), Some("RecompDeck/debrid"));
        assert_eq!(cred_target_for("proxy", "credential-manager:proxy").as_deref(), Some("RecompDeck/proxy"));
        assert_eq!(cred_target_for("account", "credential-manager:account").as_deref(), Some("RecompDeck/account"));
    }

    #[test]
    fn a_slot_never_reads_another_slots_sentinel() {
        assert_eq!(cred_target_for("proxy", "credential-manager:debrid"), None);
        assert_eq!(cred_target_for("debrid", "credential-manager:proxy"), None);
        assert_eq!(cred_target_for("account", "credential-manager:debrid"), None);
    }

    #[test]
    fn the_legacy_sentinel_reads_only_for_the_account() {
        assert_eq!(cred_target_for("account", "credential-manager").as_deref(), Some("RecompDeck/account"));
        assert_eq!(cred_target_for("debrid", "credential-manager"), None);
        assert_eq!(cred_target_for("proxy", "credential-manager"), None);
    }

    #[test]
    fn a_plain_value_is_no_sealed_secret() {
        assert_eq!(cred_target_for("account", "a-real-token"), None);
        assert_eq!(cred_target_for("debrid", ""), None);
    }
}
