//! 每个驱动的「常规」页表单描述。
//!
//! 连接对话框不是一张通用表单：MySQL/PostgreSQL 是「用户名 + 密码」，
//! PostgreSQL 还把「初始数据库」放在常规页；Redis/MongoDB 的「验证」是一个下拉，
//! 选 None 时整个连接不带任何凭据；ClickHouse 没有对应类型，需要自己定。
//! 所以表单形状由驱动声明，前端只按描述渲染。

use serde::{Deserialize, Serialize};

/// 「验证」下拉的候选项。空列表表示该驱动不显示下拉，按 `auth_mode` 渲染。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthOption {
    pub value: String,
    pub label: String,
    /// 选择该项时是否显示用户名 / 密码。
    pub needs_user: bool,
    pub needs_password: bool,
}

impl AuthOption {
    pub fn new(value: &str, label: &str, needs_user: bool, needs_password: bool) -> Self {
        Self {
            value: value.to_string(),
            label: label.to_string(),
            needs_user,
            needs_password,
        }
    }
}

/// 常规页里的单个输入项。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FormField {
    pub key: FormFieldKey,
    pub label: String,
    pub placeholder: String,
    pub required: bool,
}

/// 字段标识；前端按它决定写入 profile 的哪个属性。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FormFieldKey {
    Host,
    Port,
    User,
    Password,
    Database,
}

/// 一个驱动在「常规」页要展示的内容。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionForm {
    /// 「验证」下拉的候选项；为空表示不显示下拉。
    #[serde(default)]
    pub auth_options: Vec<AuthOption>,
    /// 默认选中的验证方式；与 `ConnectionProfile::auth` 的空值对应。
    pub default_auth: String,
    /// 常规页字段，按展示顺序。
    pub fields: Vec<FormField>,
    /// 新建连接时预填的数据库/库名；空表示不预填。
    #[serde(default)]
    pub default_database: String,
    /// 常规页底部说明；空表示不显示。
    #[serde(default)]
    pub note: String,
}

impl FormField {
    pub fn new(key: FormFieldKey, label: &str, placeholder: &str, required: bool) -> Self {
        Self {
            key,
            label: label.to_string(),
            placeholder: placeholder.to_string(),
            required,
        }
    }
}

impl ConnectionForm {
    /// 主机 + 端口 + 用户名 + 密码，最常见的 SQL 驱动形态。
    pub fn user_password(user_placeholder: &str) -> Self {
        Self {
            auth_options: Vec::new(),
            default_auth: String::new(),
            fields: vec![
                FormField::new(FormFieldKey::Host, "主机", "localhost", true),
                FormField::new(FormFieldKey::Port, "端口", "", true),
                FormField::new(FormFieldKey::User, "用户名", user_placeholder, true),
                FormField::new(FormFieldKey::Password, "密码", "", false),
            ],
            default_database: String::new(),
            note: String::new(),
        }
    }

    /// 在指定位置插入一个字段（例如 PostgreSQL 的「初始数据库」）。
    pub fn with_field(mut self, index: usize, field: FormField) -> Self {
        let index = index.min(self.fields.len());
        self.fields.insert(index, field);
        self
    }

    pub fn with_auth(mut self, default_auth: &str, options: Vec<AuthOption>) -> Self {
        self.default_auth = default_auth.to_string();
        self.auth_options = options;
        self
    }

    pub fn with_note(mut self, note: &str) -> Self {
        self.note = note.to_string();
        self
    }

    pub fn with_default_database(mut self, database: &str) -> Self {
        self.default_database = database.to_string();
        self
    }

    /// 按 `auth` 取验证项；空值或未知值回退到 `default_auth`。
    pub fn auth_option(&self, auth: &str) -> Option<&AuthOption> {
        if self.auth_options.is_empty() {
            return None;
        }
        let wanted = if auth.trim().is_empty() {
            self.default_auth.as_str()
        } else {
            auth.trim()
        };
        self.auth_options
            .iter()
            .find(|option| option.value == wanted)
            .or_else(|| {
                self.auth_options
                    .iter()
                    .find(|option| option.value == self.default_auth)
            })
            .or_else(|| self.auth_options.first())
    }
}
