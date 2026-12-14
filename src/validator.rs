use crate::Error;
use serde_json::Value;

/// One reason a value doesn't follow the CQL2 JSON schema.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ValidationIssue {
    /// What is wrong.
    pub message: String,
    /// Where in the value, as a JSON pointer.
    pub instance_path: String,
    /// Which rule of the schema, as a JSON pointer.
    pub schema_path: String,
}

#[derive(Debug)]
/// Validator for cql2 json schema
pub struct Validator {
    validator: jsonschema::Validator,
}

impl Validator {
    /// Instantiate Validator instance loading schema.
    pub fn new() -> Result<Self, Error> {
        let schema_str = include_str!("cql2.json");
        let schema_json: Value =
            serde_json::from_str(schema_str).expect("the embedded schema is valid JSON");
        let validator =
            jsonschema::validator_for(&schema_json).expect("Could not construct schema validator.");
        Ok(Validator { validator })
    }

    /// Validate CQL2 Json
    pub fn is_valid(&self, v: &Value) -> bool {
        self.validator.is_valid(v)
    }
    /// Validates a [serde_json::Value], answering quickly either way.
    ///
    /// An invalid value gives [`Error::Validation`] without details, because collecting them can take
    /// time and memory that grow exponentially with how deeply the value nests;
    /// [`Validator::iter_errors`] gives them.
    ///
    /// # Examples
    ///
    /// ```
    /// use cql2::Validator;
    /// use serde_json::json;
    ///
    /// let validator = Validator::new().unwrap();
    ///
    /// let valid = json!({
    ///     "op": "=",
    ///     "args": [
    ///         { "property": "landsat:scene_id" },
    ///         "LC82030282019133LGN00"
    ///     ]
    /// });
    /// validator.validate(&valid).unwrap();
    ///
    /// let invalid = json!({
    ///     "op": "t_before",
    ///     "args": [{"property": "updated_at"}, {"timestamp": "invalid-timestamp"}],
    /// });
    /// validator.validate(&invalid).unwrap_err();
    /// ```
    pub fn validate(&self, v: &Value) -> Result<(), Error> {
        if self.validator.is_valid(v) {
            Ok(())
        } else {
            Err(Error::Validation)
        }
    }

    /// The full evaluation, in JSON Schema's "list" output format.
    pub fn apply(&self, v: &Value) -> Value {
        serde_json::to_value(self.validator.evaluate(v).list())
            .expect("an evaluation is always written as JSON")
    }

    /// Every reason the value doesn't follow the schema.
    ///
    /// For a deeply nested invalid value this takes time and memory that grow exponentially, so
    /// call it to explain an answer [`Validator::validate`] already gave.
    pub fn iter_errors<'i>(&'i self, v: &'i Value) -> impl Iterator<Item = ValidationIssue> + 'i {
        self.validator.iter_errors(v).map(|error| ValidationIssue {
            message: error.to_string(),
            instance_path: error.instance_path().to_string(),
            schema_path: error.schema_path().to_string(),
        })
    }
}
