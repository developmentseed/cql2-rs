use crate::Expr;
use thiserror::Error;

/// Crate-specific error enum.
///
/// Variants are added as new failure modes are found. Matching exhaustively on this enum would
/// make every such addition a breaking change, so it is marked non-exhaustive.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum Error {
    /// A geometry that can't be read or converted.
    #[error("invalid geometry: {0}")]
    InvalidGeometry(String),

    /// Invalid CQL2 text
    #[error("invalid cql2-text: {0}")]
    InvalidCql2Text(String),

    /// Invalid number of arguments for the expression
    #[error("invalid number of arguments for {name}: {actual} (expected {expected})")]
    InvalidNumberOfArguments {
        /// The name of the expression or operation
        name: String,

        /// The actual number of arguments
        actual: usize,

        /// The number of arguments the expression or operation expected
        expected: usize,
    },

    /// [std::io::Error]
    #[error(transparent)]
    Io(#[from] std::io::Error),

    /// Missing argument from a function that requires one.
    #[error("function {0} is missing a required argument")]
    MissingArgument(&'static str),

    /// [std::str::ParseBoolError]
    #[error(transparent)]
    ParseBool(#[from] std::str::ParseBoolError),

    /// [std::num::ParseFloatError]
    #[error(transparent)]
    ParseFloat(#[from] std::num::ParseFloatError),

    /// [std::num::ParseIntError]
    #[error(transparent)]
    ParseInt(#[from] std::num::ParseIntError),

    /// A date or timestamp that can't be read.
    #[error("invalid timestamp: {0}")]
    InvalidTimestamp(String),

    /// A timestamp whose UTC offset is a day or more.
    ///
    /// RFC 3339 ends an offset at `23:59`. `jiff` reads one out to `25:59:59`, so it reads
    /// `2020-01-01T00:00:00+25:00` as `2019-12-30T23:00:00Z`.
    #[error("{0} has a UTC offset of 24 hours or more")]
    TimestampOffsetOutOfRange(String),

    /// Input that isn't valid cql2-json, or an item value that can't be read as an expression.
    #[error("invalid cql2-json: {0}")]
    InvalidCql2Json(String),

    /// An expression that cql2 could not write as cql2-json.
    ///
    /// An expression cql2 read can always be written, so this comes from an expression built by hand,
    /// or from a bug in cql2.
    #[error("could not write cql2-json: {0}")]
    WriteJson(String),

    /// A validation error.
    ///
    /// This holds a [serde_json::Value] that is the output from a
    /// [jsonschema::ValidationError]. We can't hold the validation error itself
    /// because it borrows from both the validated object and the validator's
    /// data.
    #[error("validation error")]
    Validation(serde_json::Value),

    /// Error Converting Expr to f64
    #[error("Could not convert Expression to f64")]
    ExprToF64(Box<Expr>),

    /// Error Converting Expr to bool
    #[error("Could not convert Expression to bool")]
    ExprToBool(Box<Expr>),

    /// Error Converting Expr to geometry
    #[error("Could not convert Expression to Geometry")]
    ExprToGeom(Box<Expr>),

    /// Error Converting Expr to DateRange
    #[error("Could not convert Expression to DateRange")]
    ExprToDateRange(Box<Expr>),

    /// Operator not implemented.
    #[error("Operator {0} is not implemented for this type.")]
    OpNotImplemented(&'static str),

    /// Invalid operator
    #[error("{0} is not a valid operator.")]
    InvalidOperator(String),

    /// Expression not reduced to boolean
    #[error("Could not reduce expression to boolean")]
    NonReduced(),

    /// Could not run arith operation
    #[error("Could not run operation.")]
    OperationError(),

    /// A name with no SQL spelling.
    ///
    /// An empty identifier prints as nothing at all, which would turn a predicate into a fragment.
    #[error("an empty name cannot be rendered as a SQL identifier")]
    EmptySqlIdentifier,

    /// A `GEOMETRYCOLLECTION` holding another `GEOMETRYCOLLECTION`.
    ///
    /// WKT allows the nesting; CQL2 does not. The cql2-json schema gives a collection's members as
    /// the six non-collection geometry types, so a nested collection has no cql2-json encoding and
    /// therefore no CQL2 expression.
    #[error("a GEOMETRYCOLLECTION cannot contain another GEOMETRYCOLLECTION: CQL2 admits only POINT, LINESTRING, POLYGON, MULTIPOINT, MULTILINESTRING and MULTIPOLYGON as members")]
    NestedGeometryCollection,

    /// An expression nests deeper than [crate::MAX_NESTING] levels.
    #[error("the expression nests deeper than {0} levels")]
    NestingTooDeep(usize),

    /// A number with no cql2-text spelling.
    ///
    /// cql2-text has no literal for an infinity or a NaN, and `f64::to_string` writes them as the
    /// bare words `inf`, `-inf` and `NaN`, which the grammar reads back as *property* names: the
    /// rendering of `1 / 0` would parse as a reference to a column called `inf`. Both values are
    /// reachable from an expression that parsed — `1 / 0` reduces to an infinity and `0 / 0` to a
    /// NaN — and there is nothing correct to emit for them, so rendering one is an error.
    ///
    /// SQL is not affected: `to_sql` writes them as `CAST('Infinity' AS DOUBLE PRECISION)` and friends.
    #[error("{0} has no cql2-text spelling: cql2-text has no literal for an infinity or a NaN")]
    NonFiniteNumber(f64),

    /// An operand of an array function that can never be an array.
    ///
    /// CQL2 allows an array, a property or a function call there. Anything else, such as the
    /// `id = 1 OR tags` in `a_contains(id = 1 OR tags, tags2)`, makes a filter that can't be true.
    #[error("{0} needs an array, a property or a function call as each operand")]
    NotAnArray(String),

    /// A NUL character in a name or a text value of a filter.
    ///
    /// PostgreSQL can't hold one in text, so it would fail there with a confusing error.
    #[error("a name or text value holds a NUL character, which SQL can't hold")]
    NulCharacter,

    /// A `LIKE` pattern that can't be read.
    #[error("invalid LIKE pattern: {0}")]
    InvalidPattern(String),
}

// Each kind keeps another crate's error as its message only, so the crate's type stays out of
// cql2's API. These name the kind at each `map_err`.
impl Error {
    pub(crate) fn geometry(error: impl std::fmt::Display) -> Error {
        Error::InvalidGeometry(error.to_string())
    }

    pub(crate) fn timestamp(error: impl std::fmt::Display) -> Error {
        Error::InvalidTimestamp(error.to_string())
    }

    pub(crate) fn pattern(error: impl std::fmt::Display) -> Error {
        Error::InvalidPattern(error.to_string())
    }

    pub(crate) fn cql2_json(error: impl std::fmt::Display) -> Error {
        Error::InvalidCql2Json(error.to_string())
    }

    pub(crate) fn write_json(error: impl std::fmt::Display) -> Error {
        Error::WriteJson(error.to_string())
    }
}
