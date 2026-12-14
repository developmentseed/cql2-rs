use cql2::{ToDuckSQL, ToSqlAst};
use std::sync::OnceLock;
use wasm_bindgen::prelude::*;

/// Parse CQL2 text format
#[wasm_bindgen(js_name = parseText)]
pub fn parse_text(s: &str) -> Result<CQL2Expression, JsError> {
    let expr = cql2::parse_text(s)?;
    Ok(CQL2Expression(expr))
}

/// Parse CQL2 JSON format
#[wasm_bindgen(js_name = parseJson)]
pub fn parse_json(s: &str) -> Result<CQL2Expression, JsError> {
    let expr = cql2::parse_json(s)?;
    Ok(CQL2Expression(expr))
}

#[wasm_bindgen(js_name = Expr)]
pub struct CQL2Expression(cql2::Expr);

#[wasm_bindgen(js_class = Expr)]
impl CQL2Expression {
    /// Create an expression from a cql2-text string, a cql2-json string or a cql2-json object
    #[wasm_bindgen(constructor)]
    pub fn new(
        #[wasm_bindgen(unchecked_param_type = "string | object")] v: JsValue,
    ) -> Result<CQL2Expression, JsError> {
        let e: cql2::Expr = if let Some(s) = v.as_string() {
            s.parse()?
        } else if v.is_object() {
            // Through JSON text, so an object nests only as deep as cql2-json may.
            let json = js_sys::JSON::stringify(&v)
                .map_err(|err| JsError::new(&String::from(js_sys::Error::from(err).to_string())))?;
            cql2::parse_json(&String::from(json))?
        } else {
            return Err(JsError::new("expected a string or an object"));
        };
        Ok(CQL2Expression(e))
    }

    /// Validate the CQL2 expression against the JSON schema
    pub fn validate(&self) -> Result<(), JsError> {
        // Compiling the embedded schema is the expensive part, so every call shares one validator.
        static VALIDATOR: OnceLock<cql2::Validator> = OnceLock::new();
        let validator =
            VALIDATOR.get_or_init(|| cql2::Validator::new().expect("the embedded schema compiles"));
        let value = self.0.to_value()?;
        validator.validate(&value)?;
        Ok(())
    }

    /// Check if the expression is valid (deprecated, use validate() instead)
    pub fn is_valid(&self) -> bool {
        self.0.is_valid()
    }

    /// Check if the expression matches the given item
    ///
    /// # Arguments
    /// * `item` - JavaScript object representing the item to match against
    pub fn matches(&self, item: JsValue) -> Result<bool, JsError> {
        let value = if item.is_null() || item.is_undefined() {
            None
        } else {
            Some(serde_wasm_bindgen::from_value(item)?)
        };
        Ok(self.0.clone().matches(value.as_ref())?)
    }

    /// Reduce the expression, optionally with an item context
    ///
    /// # Arguments
    /// * `item` - JavaScript object representing the item context for reduction
    pub fn reduce(&self, item: JsValue) -> Result<CQL2Expression, JsError> {
        let value = if item.is_null() || item.is_undefined() {
            None
        } else {
            Some(serde_wasm_bindgen::from_value(item)?)
        };
        let r = self.0.clone().reduce(value.as_ref())?;
        Ok(CQL2Expression(r))
    }

    pub fn to_json(&self) -> Result<JsValue, JsError> {
        let r = self.0.to_json()?;
        let js_value = serde_wasm_bindgen::to_value(&r)?;
        Ok(js_value)
    }

    pub fn to_json_pretty(&self) -> Result<String, JsError> {
        let r = self.0.to_json_pretty()?;
        Ok(r)
    }

    pub fn to_text(&self) -> Result<String, JsError> {
        let r = self.0.to_text()?;
        Ok(r)
    }

    /// Convert the expression to SQL
    pub fn to_sql(&self) -> Result<String, JsError> {
        Ok(self.0.to_sql()?)
    }

    /// Convert the expression to DuckDB SQL with Spatial Extension
    pub fn to_ducksql(&self) -> Result<String, JsError> {
        Ok(self.0.to_ducksql()?)
    }

    /// Add two expressions together (AND operation)
    pub fn add(&self, other: &CQL2Expression) -> CQL2Expression {
        CQL2Expression(self.0.clone() + other.0.clone())
    }

    /// Check if two expressions are equal
    pub fn equals(&self, other: &CQL2Expression) -> bool {
        self.0 == other.0
    }
}
