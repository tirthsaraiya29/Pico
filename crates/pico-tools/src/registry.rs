use pico_core::error::PicoError;
use pico_core::session::ToolResult;
use pico_core::traits::Tool;
use pico_security::{AuditLogger, ConfirmationProvider, SecurityPolicy};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::RwLock;
use tracing::{debug, error, info, warn};

pub struct ToolRegistry {
    tools: HashMap<String, Arc<dyn Tool>>,
    security_policy: RwLock<SecurityPolicy>,
    audit_logger: Option<Arc<AuditLogger>>,
    default_timeout: Duration,
}

impl ToolRegistry {
    pub fn new(security_policy: SecurityPolicy, audit_logger: Option<Arc<AuditLogger>>) -> Self {
        Self {
            tools: HashMap::new(),
            security_policy: RwLock::new(security_policy),
            audit_logger,
            default_timeout: Duration::from_secs(30),
        }
    }

    /// Dynamically sets an asynchronous confirmation provider.
    pub async fn set_confirmation_provider(&self, provider: Arc<dyn ConfirmationProvider>) {
        let mut policy = self.security_policy.write().await;
        policy.set_confirmation_provider(provider);
    }

    /// Validates that a tool's JSON Schema is a well-formed object schema with valid
    /// `properties`, `required` fields, and parameter types.
    pub fn validate_schema(
        tool_name: &str,
        schema: &serde_json::Value,
    ) -> std::result::Result<(), String> {
        if schema.get("type").and_then(|t| t.as_str()) != Some("object") {
            return Err(format!(
                "Tool '{}' schema must have type == 'object'",
                tool_name
            ));
        }

        let props = match schema.get("properties") {
            Some(p) => p.as_object().ok_or_else(|| {
                format!(
                    "Tool '{}' schema 'properties' must be a JSON object",
                    tool_name
                )
            })?,
            None => {
                return Err(format!(
                    "Tool '{}' schema must declare 'properties' object",
                    tool_name
                ))
            }
        };

        const VALID_TYPES: [&str; 7] = [
            "string", "number", "integer", "boolean", "array", "object", "null",
        ];

        for (prop_name, prop_def) in props {
            let obj = prop_def.as_object().ok_or_else(|| {
                format!(
                    "Tool '{}' property '{}' definition must be an object",
                    tool_name, prop_name
                )
            })?;
            let has_combinator =
                obj.contains_key("enum") || obj.contains_key("anyOf") || obj.contains_key("oneOf");
            if let Some(ty) = obj.get("type") {
                if let Some(s) = ty.as_str() {
                    if !VALID_TYPES.contains(&s) {
                        return Err(format!(
                            "Tool '{}' property '{}' has invalid type '{}'",
                            tool_name, prop_name, s
                        ));
                    }
                } else if let Some(arr) = ty.as_array() {
                    for item in arr {
                        let s = item.as_str().unwrap_or("");
                        if !VALID_TYPES.contains(&s) {
                            return Err(format!(
                                "Tool '{}' property '{}' has invalid type entry '{}'",
                                tool_name, prop_name, s
                            ));
                        }
                    }
                } else {
                    return Err(format!(
                        "Tool '{}' property '{}' has non-string 'type'",
                        tool_name, prop_name
                    ));
                }
            } else if !has_combinator {
                return Err(format!(
                    "Tool '{}' property '{}' must specify 'type' or combinator",
                    tool_name, prop_name
                ));
            }
        }

        if let Some(req) = schema.get("required") {
            let req_arr = req.as_array().ok_or_else(|| {
                format!("Tool '{}' schema 'required' must be an array", tool_name)
            })?;
            for item in req_arr {
                let field = item.as_str().ok_or_else(|| {
                    format!(
                        "Tool '{}' schema 'required' contains non-string entry",
                        tool_name
                    )
                })?;
                if !props.contains_key(field) {
                    return Err(format!(
                        "Tool '{}' schema 'required' field '{}' is missing from 'properties'",
                        tool_name, field
                    ));
                }
            }
        }

        Ok(())
    }

    /// Validates runtime arguments against the executable tool's declared JSON Schema.
    /// Enforced at the registry boundary because callers can invoke it directly.
    pub fn validate_arguments(
        tool_name: &str,
        schema: &serde_json::Value,
        arguments: &serde_json::Value,
    ) -> std::result::Result<(), String> {
        fn validate(
            tool_name: &str,
            schema: &serde_json::Value,
            value: &serde_json::Value,
            path: &str,
            depth: usize,
        ) -> std::result::Result<(), String> {
            if depth > 32 {
                return Err(format!(
                    "Tool '{}' arguments exceed maximum schema nesting at {}",
                    tool_name, path
                ));
            }
            if let Some(expected) = schema.get("enum").and_then(|v| v.as_array()) {
                if !expected.iter().any(|candidate| candidate == value) {
                    return Err(format!(
                        "Tool '{}' argument {} is not an allowed enum value",
                        tool_name, path
                    ));
                }
            }
            if schema
                .get("const")
                .is_some_and(|expected| expected != value)
            {
                return Err(format!(
                    "Tool '{}' argument {} does not match its constant value",
                    tool_name, path
                ));
            }
            if let Some(all) = schema.get("allOf").and_then(|v| v.as_array()) {
                for child_schema in all {
                    validate(tool_name, child_schema, value, path, depth + 1)?;
                }
            }
            if let Some(any) = schema.get("anyOf").and_then(|v| v.as_array()) {
                if !any.iter().any(|child_schema| {
                    validate(tool_name, child_schema, value, path, depth + 1).is_ok()
                }) {
                    return Err(format!(
                        "Tool '{}' argument {} matches none of its anyOf schemas",
                        tool_name, path
                    ));
                }
            }
            if let Some(one) = schema.get("oneOf").and_then(|v| v.as_array()) {
                let matches = one
                    .iter()
                    .filter(|child_schema| {
                        validate(tool_name, child_schema, value, path, depth + 1).is_ok()
                    })
                    .count();
                if matches != 1 {
                    return Err(format!(
                        "Tool '{}' argument {} must match exactly one oneOf schema",
                        tool_name, path
                    ));
                }
            }
            if let Some(not) = schema.get("not") {
                if validate(tool_name, not, value, path, depth + 1).is_ok() {
                    return Err(format!(
                        "Tool '{}' argument {} matches a forbidden schema",
                        tool_name, path
                    ));
                }
            }
            if let Some(ty) = schema.get("type") {
                let matches_type = |kind: &str| match kind {
                    "object" => value.is_object(),
                    "array" => value.is_array(),
                    "string" => value.is_string(),
                    "number" => value.is_number(),
                    "integer" => value.as_i64().is_some() || value.as_u64().is_some(),
                    "boolean" => value.is_boolean(),
                    "null" => value.is_null(),
                    _ => false,
                };
                let valid = if let Some(kind) = ty.as_str() {
                    matches_type(kind)
                } else if let Some(kinds) = ty.as_array() {
                    kinds.iter().filter_map(|v| v.as_str()).any(matches_type)
                } else {
                    false
                };
                if !valid {
                    return Err(format!(
                        "Tool '{}' argument {} has an invalid type",
                        tool_name, path
                    ));
                }
            }
            if let Some(s) = value.as_str() {
                if schema
                    .get("minLength")
                    .and_then(|v| v.as_u64())
                    .is_some_and(|n| s.chars().count() < n as usize)
                {
                    return Err(format!(
                        "Tool '{}' argument {} is shorter than minLength",
                        tool_name, path
                    ));
                }
                if schema
                    .get("maxLength")
                    .and_then(|v| v.as_u64())
                    .is_some_and(|n| s.chars().count() > n as usize)
                {
                    return Err(format!(
                        "Tool '{}' argument {} exceeds maxLength",
                        tool_name, path
                    ));
                }
            }
            if let Some(n) = value.as_f64() {
                if schema
                    .get("minimum")
                    .and_then(|v| v.as_f64())
                    .is_some_and(|min| n < min)
                {
                    return Err(format!(
                        "Tool '{}' argument {} is below minimum",
                        tool_name, path
                    ));
                }
                if schema
                    .get("maximum")
                    .and_then(|v| v.as_f64())
                    .is_some_and(|max| n > max)
                {
                    return Err(format!(
                        "Tool '{}' argument {} exceeds maximum",
                        tool_name, path
                    ));
                }
            }
            if let Some(items) = value.as_array() {
                if schema
                    .get("minItems")
                    .and_then(|v| v.as_u64())
                    .is_some_and(|n| items.len() < n as usize)
                {
                    return Err(format!(
                        "Tool '{}' argument {} has too few items",
                        tool_name, path
                    ));
                }
                if schema
                    .get("maxItems")
                    .and_then(|v| v.as_u64())
                    .is_some_and(|n| items.len() > n as usize)
                {
                    return Err(format!(
                        "Tool '{}' argument {} has too many items",
                        tool_name, path
                    ));
                }
                if let Some(item_schema) = schema.get("items") {
                    for (index, item) in items.iter().enumerate() {
                        validate(
                            tool_name,
                            item_schema,
                            item,
                            &format!("{}[{}]", path, index),
                            depth + 1,
                        )?;
                    }
                }
            }
            if let Some(object) = value.as_object() {
                let properties = schema.get("properties").and_then(|v| v.as_object());
                if let Some(required) = schema.get("required").and_then(|v| v.as_array()) {
                    for key in required.iter().filter_map(|v| v.as_str()) {
                        if !object.contains_key(key) {
                            return Err(format!(
                                "Tool '{}' is missing required argument '{}'",
                                tool_name, key
                            ));
                        }
                    }
                }
                for (key, child) in object {
                    if let Some(child_schema) = properties.and_then(|p| p.get(key)) {
                        validate(
                            tool_name,
                            child_schema,
                            child,
                            &format!("{}.{}", path, key),
                            depth + 1,
                        )?;
                    } else if schema.get("additionalProperties")
                        == Some(&serde_json::Value::Bool(false))
                    {
                        return Err(format!(
                            "Tool '{}' does not accept unknown argument '{}'",
                            tool_name, key
                        ));
                    } else if schema
                        .get("additionalProperties")
                        .is_some_and(|v| v.is_object())
                    {
                        validate(
                            tool_name,
                            schema.get("additionalProperties").unwrap(),
                            child,
                            &format!("{}.{}", path, key),
                            depth + 1,
                        )?;
                    }
                }
            }
            Ok(())
        }
        validate(tool_name, schema, arguments, "$", 0)
    }

    /// Registers a tool in the registry after validating its schema contract.
    pub fn register(&mut self, tool: Arc<dyn Tool>) {
        let schema = tool.parameters_schema();
        if let Err(err) = Self::validate_schema(tool.name(), &schema) {
            // Never make an invalid tool executable or visible to the decision model.
            // A debug-only assertion is insufficient because release builds must fail closed too.
            warn!(tool = %tool.name(), error = %err, "Rejected tool with invalid schema");
            return;
        }
        debug!(name = %tool.name(), "Registered tool");
        self.tools.insert(tool.name().to_string(), tool);
    }

    /// Registers a batch of tools into the registry efficiently.
    pub fn register_batch(&mut self, tools: Vec<Arc<dyn Tool>>) {
        let count = tools.len();
        for tool in tools {
            self.register(tool);
        }
        info!(count = count, "Registered batch of tools");
    }

    /// Sets tool execution timeout.
    pub fn set_timeout(&mut self, timeout: Duration) {
        self.default_timeout = timeout;
    }

    /// Returns a deterministically sorted list of all registered tools.
    pub fn all_tools(&self) -> Vec<Arc<dyn Tool>> {
        let mut list: Vec<Arc<dyn Tool>> = self.tools.values().cloned().collect();
        list.sort_by(|a, b| a.name().cmp(b.name()));
        list
    }

    /// Retrieves a specific tool by name.
    pub fn get_tool(&self, name: &str) -> Option<Arc<dyn Tool>> {
        self.tools.get(name).cloned()
    }

    /// Returns deterministically ordered tool definitions JSON array.
    pub fn get_tool_definitions(&self) -> Vec<serde_json::Value> {
        self.all_tools()
            .into_iter()
            .map(|t| {
                serde_json::json!({
                    "type": "function",
                    "function": {
                        "name": t.name(),
                        "description": t.description(),
                        "parameters": t.parameters_schema()
                    }
                })
            })
            .collect()
    }

    /// Executes a tool call with safety validation, permission check, and audit logging.
    /// Executes a tool call without an associated conversation session.
    pub async fn execute_call(
        &self,
        call_id: &str,
        tool_name: &str,
        arguments: serde_json::Value,
    ) -> ToolResult {
        self.execute_call_in_session(None, call_id, tool_name, arguments)
            .await
    }

    /// Executes a tool call while binding any required approval to its originating session.
    pub async fn execute_call_in_session(
        &self,
        session_id: Option<&str>,
        call_id: &str,
        tool_name: &str,
        arguments: serde_json::Value,
    ) -> ToolResult {
        let start = Instant::now();
        let tool = match self.tools.get(tool_name) {
            Some(t) => t.clone(),
            None => {
                let err_msg = format!("Tool '{}' is not registered", tool_name);
                if let Some(ref audit) = self.audit_logger {
                    audit.log_attempt(
                        tool_name,
                        "Unknown",
                        &arguments,
                        "NotFound",
                        Some(start.elapsed().as_millis() as u64),
                        Some(&err_msg),
                    );
                }
                return ToolResult {
                    call_id: call_id.to_string(),
                    name: tool_name.to_string(),
                    success: false,
                    content: serde_json::json!({ "error": err_msg }),
                    error: Some(err_msg),
                    execution_duration_ms: start.elapsed().as_millis() as u64,
                };
            }
        };

        if let Err(err_msg) =
            Self::validate_arguments(tool_name, &tool.parameters_schema(), &arguments)
        {
            warn!(tool = %tool_name, error = %err_msg, "Rejected tool call with invalid arguments");
            if let Some(ref audit) = self.audit_logger {
                audit.log_attempt(
                    tool_name,
                    &format!("{:?}", tool.permission_tier()),
                    &arguments,
                    "InvalidArguments",
                    Some(start.elapsed().as_millis() as u64),
                    Some(&err_msg),
                );
            }
            return ToolResult {
                call_id: call_id.to_string(),
                name: tool_name.to_string(),
                success: false,
                content: serde_json::json!({ "error": err_msg }),
                error: Some(err_msg),
                execution_duration_ms: start.elapsed().as_millis() as u64,
            };
        }

        let tier = tool.permission_tier();
        let tier_str = format!("{:?}", tier);

        // Security permission check
        let verify_res = {
            let policy = self.security_policy.read().await;
            policy
                .verify_permission_for_session(session_id, tool_name, tier, &arguments)
                .await
        };

        if let Err(e) = verify_res {
            let err_msg = e.to_string();
            warn!(tool = %tool_name, error = %err_msg, "Tool execution denied by security policy");
            if let Some(ref audit) = self.audit_logger {
                audit.log_attempt(
                    tool_name,
                    &tier_str,
                    &arguments,
                    "Denied",
                    Some(start.elapsed().as_millis() as u64),
                    Some(&err_msg),
                );
            }
            return ToolResult {
                call_id: call_id.to_string(),
                name: tool_name.to_string(),
                success: false,
                content: serde_json::json!({ "error": err_msg }),
                error: Some(err_msg),
                execution_duration_ms: start.elapsed().as_millis() as u64,
            };
        }

        // Execute tool with timeout
        debug!(tool = %tool_name, "Executing tool");
        let timeout = self.default_timeout;
        let exec_future = tool.execute(arguments.clone());

        let res = match tokio::time::timeout(timeout, exec_future).await {
            Ok(inner_res) => inner_res,
            Err(_) => Err(PicoError::Timeout(timeout.as_millis() as u64)),
        };

        let duration_ms = start.elapsed().as_millis() as u64;

        match res {
            Ok(val) => {
                info!(tool = %tool_name, duration_ms, "Tool executed successfully");
                if let Some(ref audit) = self.audit_logger {
                    audit.log_attempt(
                        tool_name,
                        &tier_str,
                        &arguments,
                        "Success",
                        Some(duration_ms),
                        None,
                    );
                }
                ToolResult {
                    call_id: call_id.to_string(),
                    name: tool_name.to_string(),
                    success: true,
                    content: val,
                    error: None,
                    execution_duration_ms: duration_ms,
                }
            }
            Err(e) => {
                let err_msg = e.to_string();
                error!(tool = %tool_name, error = %err_msg, "Tool execution failed");
                if let Some(ref audit) = self.audit_logger {
                    audit.log_attempt(
                        tool_name,
                        &tier_str,
                        &arguments,
                        "Failed",
                        Some(duration_ms),
                        Some(&err_msg),
                    );
                }
                ToolResult {
                    call_id: call_id.to_string(),
                    name: tool_name.to_string(),
                    success: false,
                    content: serde_json::json!({ "error": err_msg }),
                    error: Some(err_msg),
                    execution_duration_ms: duration_ms,
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pico_core::traits::PermissionTier;

    struct InvalidSchemaTool;

    #[async_trait::async_trait]
    impl Tool for InvalidSchemaTool {
        fn name(&self) -> &str {
            "invalid_schema_tool"
        }

        fn description(&self) -> &str {
            "A deliberately malformed test tool"
        }

        fn parameters_schema(&self) -> serde_json::Value {
            serde_json::json!({ "type": "array" })
        }

        fn permission_tier(&self) -> PermissionTier {
            PermissionTier::ReadOnly
        }

        async fn execute(
            &self,
            _arguments: serde_json::Value,
        ) -> pico_core::error::Result<serde_json::Value> {
            Ok(serde_json::json!({}))
        }
    }

    #[test]
    fn runtime_argument_validation_rejects_missing_wrong_and_extra_values() {
        let schema = serde_json::json!({
            "type": "object",
            "properties": {
                "name": { "type": "string", "minLength": 2, "maxLength": 8 },
                "count": { "type": "integer", "minimum": 1, "maximum": 5 },
                "tags": { "type": "array", "items": { "type": "string" }, "maxItems": 2 }
            },
            "required": ["name", "count"],
            "additionalProperties": false
        });
        assert!(ToolRegistry::validate_arguments(
            "test",
            &schema,
            &serde_json::json!({"name":"pico","count":3,"tags":["voice"]})
        )
        .is_ok());
        assert!(ToolRegistry::validate_arguments(
            "test",
            &schema,
            &serde_json::json!({"name":"pico"})
        )
        .is_err());
        assert!(ToolRegistry::validate_arguments(
            "test",
            &schema,
            &serde_json::json!({"name":"pico","count":"3"})
        )
        .is_err());
        assert!(ToolRegistry::validate_arguments(
            "test",
            &schema,
            &serde_json::json!({"name":"pico","count":3,"admin":true})
        )
        .is_err());
        assert!(ToolRegistry::validate_arguments(
            "test",
            &schema,
            &serde_json::json!({"name":"pico","count":9})
        )
        .is_err());
    }

    #[test]
    fn nested_argument_schemas_are_validated() {
        let schema = serde_json::json!({
            "type": "object",
            "properties": {
                "options": {
                    "type": "object",
                    "properties": {"enabled":{"type":"boolean"}},
                    "required":["enabled"],
                    "additionalProperties":false
                }
            },
            "required":["options"],
            "additionalProperties":false
        });
        assert!(ToolRegistry::validate_arguments(
            "nested",
            &schema,
            &serde_json::json!({"options":{"enabled":true}})
        )
        .is_ok());
        assert!(ToolRegistry::validate_arguments(
            "nested",
            &schema,
            &serde_json::json!({"options":{"enabled":"yes"}})
        )
        .is_err());
    }

    struct SchemaGuardTool(std::sync::Arc<std::sync::atomic::AtomicBool>);

    #[async_trait::async_trait]
    impl Tool for SchemaGuardTool {
        fn name(&self) -> &str {
            "schema_guard"
        }
        fn description(&self) -> &str {
            "Test tool proving registry argument enforcement"
        }
        fn parameters_schema(&self) -> serde_json::Value {
            serde_json::json!({
                "type":"object",
                "properties":{"count":{"type":"integer","minimum":1}},
                "required":["count"],
                "additionalProperties":false
            })
        }
        fn permission_tier(&self) -> PermissionTier {
            PermissionTier::ReadOnly
        }
        async fn execute(
            &self,
            _arguments: serde_json::Value,
        ) -> pico_core::error::Result<serde_json::Value> {
            self.0.store(true, std::sync::atomic::Ordering::SeqCst);
            Ok(serde_json::json!({"executed":true}))
        }
    }

    #[tokio::test]
    async fn registry_rejects_invalid_arguments_before_tool_execution() {
        let executed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let mut registry = ToolRegistry::new(SecurityPolicy::new(false, false), None);
        registry.register(std::sync::Arc::new(SchemaGuardTool(executed.clone())));
        let result = registry
            .execute_call(
                "call-invalid",
                "schema_guard",
                serde_json::json!({"count":"one","unexpected":true}),
            )
            .await;
        assert!(!result.success);
        assert!(!executed.load(std::sync::atomic::Ordering::SeqCst));
    }

    #[test]
    fn schema_combinators_are_enforced() {
        let any_of = serde_json::json!({"anyOf":[{"type":"string"},{"type":"integer"}]});
        assert!(
            ToolRegistry::validate_arguments("union", &any_of, &serde_json::json!("hello")).is_ok()
        );
        assert!(
            ToolRegistry::validate_arguments("union", &any_of, &serde_json::json!(false)).is_err()
        );
        let one_of = serde_json::json!({"oneOf":[{"type":"number"},{"minimum":0}]});
        assert!(
            ToolRegistry::validate_arguments("exclusive", &one_of, &serde_json::json!(4)).is_err()
        );
    }

    #[test]
    fn invalid_schema_tools_are_never_registered() {
        let mut registry = ToolRegistry::new(SecurityPolicy::new(false, false), None);
        registry.register(Arc::new(InvalidSchemaTool));
        assert!(registry.get_tool("invalid_schema_tool").is_none());
        assert!(registry.all_tools().is_empty());
    }

    #[test]
    fn test_validate_schema_catches_malformed_definitions() {
        let valid = serde_json::json!({
            "type": "object",
            "properties": {
                "path": { "type": "string" },
                "lines": { "type": "integer" }
            },
            "required": ["path"]
        });
        assert!(ToolRegistry::validate_schema("valid_tool", &valid).is_ok());

        let missing_prop = serde_json::json!({
            "type": "object",
            "properties": { "path": { "type": "string" } },
            "required": ["nonexistent"]
        });
        assert!(ToolRegistry::validate_schema("bad_req", &missing_prop).is_err());

        let bad_type = serde_json::json!({
            "type": "object",
            "properties": { "x": { "type": "float64" } }
        });
        assert!(ToolRegistry::validate_schema("bad_type", &bad_type).is_err());
    }
}
