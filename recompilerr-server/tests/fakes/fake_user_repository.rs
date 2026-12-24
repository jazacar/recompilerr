use std::collections::HashMap;
use std::sync::Mutex;

use async_trait::async_trait;
use recompilerr_server::data::model::user::User;
use recompilerr_server::data::repo::repo_error::RepoError;
use recompilerr_server::data::repo::user_repository::UserRepository;

#[derive(Default)]
pub struct FakeUserRepository {
    users: Mutex<HashMap<String, User>>,
}

#[allow(dead_code)]
impl FakeUserRepository {
    pub fn new() -> Self {
        Self::default()
    }
}

#[async_trait]
impl UserRepository for FakeUserRepository {
    async fn count(&self) -> Result<i64, RepoError> {
        Ok(self.users.lock().unwrap().len() as i64)
    }

    async fn list(&self) -> Result<Vec<User>, RepoError> {
        Ok(self.users.lock().unwrap().values().cloned().collect())
    }

    async fn find_by_id(&self, id: &str) -> Result<Option<User>, RepoError> {
        Ok(self.users.lock().unwrap().get(id).cloned())
    }

    async fn find_by_username(&self, username: &str) -> Result<Option<User>, RepoError> {
        let low = username.to_lowercase();
        Ok(self
            .users
            .lock()
            .unwrap()
            .values()
            .find(|u| u.username.to_lowercase() == low)
            .cloned())
    }

    async fn create(&self, user: &User) -> Result<User, RepoError> {
        let mut map = self.users.lock().unwrap();
        if map
            .values()
            .any(|u| u.username.eq_ignore_ascii_case(&user.username))
        {
            return Err(RepoError::Conflict("username already exists".to_string()));
        }
        map.insert(user.id.clone(), user.clone());
        Ok(user.clone())
    }

    async fn update(&self, user: &User) -> Result<User, RepoError> {
        let mut map = self.users.lock().unwrap();
        if !map.contains_key(&user.id) {
            return Err(RepoError::NotFound(user.id.clone()));
        }
        map.insert(user.id.clone(), user.clone());
        Ok(user.clone())
    }

    async fn update_last_login(&self, id: &str, timestamp: &str) -> Result<(), RepoError> {
        if let Some(u) = self.users.lock().unwrap().get_mut(id) {
            u.last_login_at = Some(timestamp.to_string());
        }
        Ok(())
    }

    async fn delete(&self, id: &str) -> Result<bool, RepoError> {
        Ok(self.users.lock().unwrap().remove(id).is_some())
    }
}
