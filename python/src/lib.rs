#![allow(clippy::result_large_err)]
use ::cql2::{ToDuckSQL, ToSqlAst};
use pyo3::{
    create_exception,
    exceptions::{PyException, PyIOError, PyTypeError, PyValueError},
    prelude::*,
    types::PyDict,
};
use serde_json::Value;
use std::{path::PathBuf, sync::OnceLock};

create_exception!(cql2, ValidationError, PyValueError);
create_exception!(cql2, ParseError, PyValueError);

/// Crate-specific error enum.
#[allow(clippy::large_enum_variant)]
enum Error {
    Cql2(::cql2::Error),
    Pythonize(pythonize::PythonizeError),
    Python(PyErr),
}

/// Crate specific result type.
type Result<T> = std::result::Result<T, Error>;

/// A CQL2 expression.
#[pyclass]
struct Expr(::cql2::Expr);

/// A validator for CQL2 JSON, with the schema compiled once at construction.
#[pyclass]
struct Validator(::cql2::Validator);

#[pymethods]
impl Validator {
    #[new]
    fn new() -> PyResult<Self> {
        ::cql2::Validator::new()
            .map(Validator)
            .map_err(|err| PyErr::from(Error::from(err)))
    }

    fn validate(&self, expr: &Expr) -> PyResult<()> {
        let value = expr.0.to_value().map_err(Error::from)?;
        self.0
            .validate(&value)
            .map_err(|err| ValidationError::new_err(err.to_string()))
    }

    fn is_valid(&self, expr: &Expr) -> PyResult<bool> {
        let value = expr.0.to_value().map_err(Error::from)?;
        Ok(self.0.is_valid(&value))
    }
}

#[pyfunction]
fn parse_file(path: PathBuf) -> Result<Expr> {
    ::cql2::parse_file(path).map(Expr).map_err(Error::from)
}

#[pyfunction]
fn parse_json(s: &str) -> PyResult<Expr> {
    ::cql2::parse_json(s)
        .map(Expr)
        .map_err(|err| ParseError::new_err(err.to_string()))
}

#[pyfunction]
fn parse_text(s: &str) -> PyResult<Expr> {
    ::cql2::parse_text(s)
        .map(Expr)
        .map_err(|err| ParseError::new_err(err.to_string()))
}

#[pymethods]
impl Expr {
    #[new]
    fn new(cql2: Bound<'_, PyAny>) -> Result<Self> {
        if let Ok(s) = cql2.extract::<&str>() {
            s.parse().map(Expr).map_err(Error::from)
        } else {
            // Through JSON text, so a dict nests only as deep as cql2-json may.
            let py = cql2.py();
            let options = PyDict::new(py);
            options.set_item("default", wrap_pyfunction!(timestamp_or_date, py)?)?;
            let json: String = py
                .import("json")?
                .call_method("dumps", (&cql2,), Some(&options))?
                .extract()?;
            let expr = ::cql2::parse_json(&json)?;
            Ok(Expr(expr))
        }
    }

    fn validate(&self) -> PyResult<()> {
        // Compiling the embedded schema is the expensive part, so every call shares one validator.
        static VALIDATOR: OnceLock<Validator> = OnceLock::new();
        VALIDATOR
            .get_or_init(|| Validator::new().expect("the embedded schema compiles"))
            .validate(self)
    }

    fn matches(&self, item: Bound<'_, PyDict>) -> Result<bool> {
        let value: Value = pythonize::depythonize(&item)?;
        self.0.clone().matches(Some(&value)).map_err(Error::from)
    }

    #[pyo3(signature = (item=None))]
    fn reduce(&self, item: Option<Bound<'_, PyDict>>) -> Result<Expr> {
        let value = item.map(|item| pythonize::depythonize(&item)).transpose()?;
        self.0
            .clone()
            .reduce(value.as_ref())
            .map(Expr)
            .map_err(Error::from)
    }

    fn to_json<'py>(&self, py: Python<'py>) -> Result<Bound<'py, PyAny>> {
        pythonize::pythonize(py, &self.0).map_err(Error::from)
    }

    fn to_text(&self) -> Result<String> {
        self.0.to_text().map_err(Error::from)
    }

    fn to_sql(&self) -> Result<String> {
        self.0.to_sql().map_err(Error::from)
    }

    fn to_ducksql(&self) -> Result<String> {
        self.0.to_ducksql().map_err(Error::from)
    }

    fn __add__(&self, rhs: &Expr) -> Result<Expr> {
        Ok(Expr(self.0.clone() + rhs.0.clone()))
    }

    fn __eq__(&self, rhs: &Expr) -> bool {
        self.0 == rhs.0
    }

    fn __str__(&self) -> Result<String> {
        self.to_text()
    }

    fn __repr__(&self) -> Result<String> {
        Ok(format!("Expr({})", self.to_text()?))
    }
}

impl From<Error> for PyErr {
    fn from(error: Error) -> PyErr {
        use ::cql2::Error::*;
        match error {
            Error::Cql2(error) => match error {
                InvalidCql2Text(..) | InvalidCql2Json(..) => ParseError::new_err(error.to_string()),
                Validation => ValidationError::new_err(error.to_string()),
                InvalidGeometry(..)
                | InvalidTimestamp(..)
                | InvalidPattern(..)
                | InvalidNumberOfArguments { .. }
                | MissingArgument(..)
                | NestingTooDeep(..)
                | ParseBool(..)
                | ParseFloat(..)
                | ParseInt(..) => PyValueError::new_err(error.to_string()),
                Io(err) => PyIOError::new_err(err.to_string()),
                _ => PyException::new_err(error.to_string()),
            },
            Error::Pythonize(error) => error.into(),
            Error::Python(error) => error,
        }
    }
}

impl From<::cql2::Error> for Error {
    fn from(value: ::cql2::Error) -> Self {
        Error::Cql2(value)
    }
}

impl From<pythonize::PythonizeError> for Error {
    fn from(value: pythonize::PythonizeError) -> Self {
        Error::Pythonize(value)
    }
}

impl From<PyErr> for Error {
    fn from(value: PyErr) -> Self {
        Error::Python(value)
    }
}

/// Writes a `datetime` as a cql2-json timestamp in UTC and a `date` as a cql2-json date, for
/// `json.dumps`, which calls this for each value it can't write itself. CQL2 timestamps are in UTC,
/// so a `datetime` without a timezone is read as UTC.
#[pyfunction]
fn timestamp_or_date<'py>(value: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
    let py = value.py();
    let datetime = py.import("datetime")?;
    let json = PyDict::new(py);
    // `datetime` is a kind of `date`, so it is asked about first.
    if value.is_instance(&datetime.getattr("datetime")?)? {
        let utc = datetime.getattr("timezone")?.getattr("utc")?;
        let instant = if value.call_method0("utcoffset")?.is_none() {
            let options = PyDict::new(py);
            options.set_item("tzinfo", utc)?;
            value.call_method("replace", (), Some(&options))?
        } else {
            value.call_method1("astimezone", (utc,))?
        };
        json.set_item("timestamp", instant.call_method0("isoformat")?)?;
    } else if value.is_instance(&datetime.getattr("date")?)? {
        json.set_item("date", value.call_method0("isoformat")?)?;
    } else {
        return Err(PyTypeError::new_err(format!(
            "Object of type {} is not JSON serializable",
            value.get_type().name()?
        )));
    }
    Ok(json.into_any())
}

#[pyfunction]
fn main(py: Python<'_>) {
    use clap::Parser;

    let signal = py.import("signal").unwrap();
    signal
        .getattr("signal")
        .unwrap()
        .call1((
            signal.getattr("SIGINT").unwrap(),
            signal.getattr("SIG_DFL").unwrap(),
        ))
        .unwrap();
    let args: Vec<_> = std::env::args().skip(1).collect();
    ::cql2_cli::Cli::parse_from(args).run()
}

/// A Python module implemented in Rust.
#[pymodule]
fn cql2(py: Python<'_>, m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<Expr>()?;
    m.add_class::<Validator>()?;
    m.add_function(wrap_pyfunction!(main, m)?)?;
    m.add_function(wrap_pyfunction!(parse_file, m)?)?;
    m.add_function(wrap_pyfunction!(parse_text, m)?)?;
    m.add_function(wrap_pyfunction!(parse_json, m)?)?;
    m.add("ParseError", py.get_type::<ParseError>())?;
    m.add("ValidationError", py.get_type::<ValidationError>())?;
    m.add("__version__", env!("CARGO_PKG_VERSION"))?;
    Ok(())
}
