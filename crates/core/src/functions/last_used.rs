/// Keeps the value of the last key, which is the one of every row in practice.
#[derive(Debug)]
pub struct LastUsed<T>(Option<(String, T)>);

impl<T> Default for LastUsed<T> {
    fn default() -> Self {
        Self(None)
    }
}

impl<T> LastUsed<T> {
    /// The value of `key`, which `create` makes unless it is the last one.
    pub fn get<E>(&mut self, key: &str, create: impl FnOnce(&str) -> Result<T, E>) -> Result<&mut T, E> {
        if self.0.as_ref().is_none_or(|(last, _)| last != key) {
            self.0 = Some((key.to_owned(), create(key)?));
        }

        let (_, value) = self.0.as_mut().expect("the value was created above");
        Ok(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creates_a_value_when_the_key_changes() {
        let mut cache = LastUsed::default();
        let mut created = Vec::new();

        for key in ["a", "a", "b", "", "b"] {
            let value = cache.get(key, |key| {
                created.push(key.to_owned());
                Ok::<_, ()>(key.len())
            });
            assert_eq!(value, Ok(&mut key.len()));
        }
        assert_eq!(created, ["a", "b", "", "b"]);
    }

    #[test]
    fn an_error_is_not_kept() {
        let mut cache = LastUsed::<i32>::default();
        assert_eq!(cache.get("b", |_| Err("failed")), Err("failed"));
        assert_eq!(cache.get("b", |_| Ok::<_, &str>(2)), Ok(&mut 2));
    }
}
