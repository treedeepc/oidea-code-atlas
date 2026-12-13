//! Small task/pointer records keep a verified previous value because host overwrites can tear.
use super::*;
use serde::de::DeserializeOwned;

fn invalid(path: &str) -> BridgeError {
    BridgeError::new(
        "ANALYSIS_CHECKPOINT",
        format!("分析记录损坏且没有可验证备份：{path}"),
    )
}

fn decode<T: DeserializeOwned>(
    raw: &str,
    limit: usize,
    valid: &impl Fn(&T) -> bool,
) -> Option<Option<T>> {
    if raw.len() > limit {
        return None;
    }
    let value: Option<T> = serde_json::from_str(raw).ok()?;
    if value.as_ref().is_some_and(|value| !valid(value)) {
        return None;
    }
    Some(value)
}

pub(super) fn read<T: DeserializeOwned>(
    files: &dyn Files,
    path: &str,
    limit: usize,
    valid: impl Fn(&T) -> bool,
) -> Result<Option<T>> {
    let primary = files.read(path);
    if let Ok(Some(raw)) = &primary
        && let Some(value) = decode(raw, limit, &valid)
    {
        return Ok(value);
    }
    let previous = files.read(&format!("{path}.previous"));
    if let Ok(Some(raw)) = &previous
        && let Some(value) = decode(raw, limit, &valid)
    {
        return Ok(value);
    }
    match primary {
        Err(error) => Err(error.into()),
        Ok(None) => match previous {
            Ok(None) => Ok(None),
            Err(error) => Err(error.into()),
            _ => Err(invalid(path)),
        },
        // Older versions cleared records with an empty file. New clears use an explicit null.
        Ok(Some(raw)) if raw.is_empty() && matches!(previous, Ok(None)) => Ok(None),
        _ => Err(invalid(path)),
    }
}

fn write_verified(files: &dyn Files, path: &str, raw: &str) -> Result<()> {
    let result = files.write(path, raw);
    if files.read(path).ok().flatten().as_deref() == Some(raw) {
        return Ok(());
    }
    match result {
        Err(error) => Err(error.into()),
        Ok(()) => Err(BridgeError::new(
            "ANALYSIS_CHECKPOINT",
            format!("分析记录写入后校验失败：{path}"),
        )),
    }
}

pub(super) fn write<T: Serialize + DeserializeOwned>(
    files: &dyn Files,
    path: &str,
    value: Option<&T>,
    limit: usize,
    valid: impl Fn(&T) -> bool,
) -> Result<()> {
    if value.is_some_and(|value| !valid(value)) {
        return Err(invalid(path));
    }
    let raw = serde_json::to_string(&value)
        .map_err(|error| BridgeError::new("ANALYSIS_CHECKPOINT", error.to_string()))?;
    if raw.len() > limit {
        return Err(BridgeError::new(
            "ANALYSIS_CHECKPOINT",
            "分析记录超出安全大小限制",
        ));
    }
    if let Some(current) = files.read(path)? {
        if current == raw {
            return Ok(());
        }
        // Never copy a torn primary over the only valid previous record.
        if decode::<T>(&current, limit, &valid).is_some() {
            let previous = format!("{path}.previous");
            if files.read(&previous)?.as_deref() != Some(current.as_str()) {
                write_verified(files, &previous, &current)?;
            }
        }
    }
    write_verified(files, path, &raw)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[derive(Default)]
    struct Memory {
        files: RefCell<BTreeMap<String, String>>,
        fail: RefCell<Option<(String, bool)>>,
    }
    impl Files for Memory {
        fn read(&self, path: &str) -> std::result::Result<Option<String>, String> {
            Ok(self.files.borrow().get(path).cloned())
        }
        fn write(&self, path: &str, text: &str) -> std::result::Result<(), String> {
            let failure = self.fail.borrow().clone();
            if let Some((target, full)) = failure
                && target == path
            {
                self.files
                    .borrow_mut()
                    .insert(path.into(), if full { text.into() } else { "{".into() });
                return Err("injected write failure".into());
            }
            self.files.borrow_mut().insert(path.into(), text.into());
            Ok(())
        }
    }
    fn load(files: &Memory) -> Result<Option<Value>> {
        read(files, ".atlas/test.json", 4096, |_| true)
    }
    fn save(files: &Memory, value: Option<&Value>) -> Result<()> {
        write(files, ".atlas/test.json", value, 4096, |_| true)
    }

    #[test]
    fn torn_primary_recovers_previous_and_retry_does_not_destroy_it() {
        let files = Memory::default();
        let first = json!({"generation":1});
        save(&files, Some(&first)).unwrap();
        *files.fail.borrow_mut() = Some((".atlas/test.json".into(), false));
        assert!(save(&files, Some(&json!({"generation":2}))).is_err());
        assert_eq!(load(&files).unwrap(), Some(first.clone()));
        assert!(save(&files, Some(&json!({"generation":3}))).is_err());
        assert_eq!(load(&files).unwrap(), Some(first));
    }

    #[test]
    fn failed_backup_preserves_primary_and_full_write_with_error_is_verified() {
        let files = Memory::default();
        let first = json!({"generation":1});
        save(&files, Some(&first)).unwrap();
        *files.fail.borrow_mut() = Some((".atlas/test.json.previous".into(), false));
        assert!(save(&files, Some(&json!({"generation":2}))).is_err());
        assert_eq!(load(&files).unwrap(), Some(first));
        *files.fail.borrow_mut() = Some((".atlas/test.json".into(), true));
        let second = json!({"generation":2});
        save(&files, Some(&second)).unwrap();
        assert_eq!(load(&files).unwrap(), Some(second));
    }

    #[test]
    fn explicit_clear_does_not_resurrect_backup_but_torn_empty_primary_does() {
        let files = Memory::default();
        let first = json!({"runId":"saved"});
        save(&files, Some(&first)).unwrap();
        save(&files, None).unwrap();
        assert_eq!(load(&files).unwrap(), None);
        files
            .files
            .borrow_mut()
            .insert(".atlas/test.json".into(), String::new());
        assert_eq!(load(&files).unwrap(), Some(first));
    }
    #[test]
    fn failed_new_run_after_clear_does_not_resurrect_the_previous_task() {
        let files = Memory::default();
        save(&files, Some(&json!({"runId":"finished"}))).unwrap();
        save(&files, None).unwrap();
        *files.fail.borrow_mut() = Some((".atlas/test.json".into(), false));
        assert!(save(&files, Some(&json!({"runId":"new"}))).is_err());
        assert_eq!(load(&files).unwrap(), None);
    }
}
