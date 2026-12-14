use anyhow::{anyhow, Result};
use clap::{ArgAction, Parser, ValueEnum};
use cql2::{Expr, ToDuckSQL, ToSqlAst, Validator};
use std::io::Read;

/// The CQL2 command-line interface.
#[derive(Debug, Parser)]
#[command(version, about, long_about = None)]
pub struct Cli {
    /// Path to NDJSON file to filter (if set, filters using the CQL2 expression)
    #[arg(short, long)]
    filter: Option<String>,

    /// The input CQL2
    ///
    /// If not provided, or `-`, the CQL2 will be read from standard input. The
    /// type (json or text) will be auto-detected. To specify a format, use
    /// --input-format.
    input: Option<String>,

    /// The input format.
    ///
    /// If not provided, the format will be auto-detected from the input.
    #[arg(short, long)]
    input_format: Option<InputFormat>,

    /// The output format.
    ///
    /// If not provided, the format will be the same as the input.
    #[arg(short, long)]
    output_format: Option<OutputFormat>,

    /// Don't validate the CQL2
    #[arg(long)]
    no_validate: bool,

    /// Reduce the CQL2
    #[arg(long)]
    reduce: bool,

    /// Verbosity.
    ///
    /// Provide this argument several times to turn up the chatter.
    #[arg(short, long, action = ArgAction::Count)]
    verbose: u8,
}

/// The input CQL2 format.
#[derive(Debug, ValueEnum, Clone)]
pub enum InputFormat {
    /// cql2-json
    Json,

    /// cql2-text
    Text,
}

/// The output CQL2 format.
#[derive(Debug, ValueEnum, Clone)]
enum OutputFormat {
    /// cql2-json, pretty-printed
    JsonPretty,

    /// cql2-json, compact
    Json,

    /// cql2-text
    Text,

    /// SQL for PostgreSQL
    Sql,

    /// SQL for DuckDB with its spatial extension (experimental, subject to change)
    Ducksql,
}

impl Cli {
    /// Runs the cli.
    ///
    /// # Examples
    ///
    /// ```
    /// use cql2_cli::Cli;
    /// use clap::Parser;
    ///
    /// let cli = Cli::try_parse_from(&["cql2", "landsat:scene_id = 'LC82030282019133LGN00'"]).unwrap();
    /// cli.run();
    /// ```
    pub fn run(self) {
        if let Err(err) = self.run_inner() {
            eprintln!("{}", err);
            std::process::exit(1)
        }
    }

    pub fn run_inner(self) -> Result<()> {
        if let Some(filter_path) = self.filter.as_ref() {
            use std::{
                fs::File,
                io::{BufRead, BufReader},
            };
            // Use self.input as the CQL2 expression
            let expr_str = self.input.as_ref().ok_or_else(|| {
                anyhow!("CQL2 expression required as positional argument when using --filter")
            })?;
            let expr: Expr = if expr_str.trim_start().starts_with('{') {
                cql2::parse_json(expr_str)?
            } else {
                cql2::parse_text(expr_str)?
            };
            let file = File::open(filter_path)?;
            let reader = BufReader::new(file);
            reader
                .lines()
                .map(|line| {
                    let line = line?;
                    Ok(serde_json::from_str(&line)?)
                })
                .collect::<Result<Vec<_>, anyhow::Error>>()?
                .into_iter()
                // An evaluation error is reported rather than dropped: a filter that cannot be
                // evaluated is not the same answer as a filter that matches nothing.
                .try_for_each(|value| -> Result<(), anyhow::Error> {
                    if let Some(matched) = expr.filter(&[value])?.pop() {
                        println!("{}", serde_json::to_string(matched)?);
                    }
                    Ok(())
                })?;
            return Ok(());
        }
        let input = self
            .input
            .filter(|input| input != "-")
            .map(Ok)
            .unwrap_or_else(read_stdin)?;
        let input_format = self.input_format.unwrap_or_else(|| {
            if input.trim_start().starts_with('{') {
                InputFormat::Json
            } else {
                InputFormat::Text
            }
        });
        let mut expr: Expr = match input_format {
            InputFormat::Json => cql2::parse_json(&input)?,
            InputFormat::Text => match cql2::parse_text(&input) {
                Ok(expr) => expr,
                Err(err) => {
                    return Err(anyhow!("[ERROR] Parsing error: {input}\n{err}"));
                }
            },
        };
        if self.reduce {
            expr = expr.reduce(None)?;
        }
        if !self.no_validate {
            let validator = Validator::new().unwrap();
            let value = serde_json::to_value(&expr).unwrap();
            if validator.validate(&value).is_err() {
                // The reasons can take long to collect, so they are only asked for with `-v`.
                let mut issues = validator.iter_errors(&value);
                return Err(anyhow!(
                    "[ERROR] Invalid CQL2: {input}\n{}",
                    match self.verbose {
                        0 => "For more detailed validation information, use -v".to_string(),
                        1 => format!(
                            "For more detailed validation information, use -vv\n{}",
                            issues.next().map(|issue| issue.message).unwrap_or_default()
                        ),
                        _ => issues
                            .map(|issue| match issue.instance_path.as_str() {
                                "" => issue.message,
                                path => format!("{path}: {}", issue.message),
                            })
                            .collect::<Vec<_>>()
                            .join("\n"),
                    }
                ));
            }
        }
        let output_format = self.output_format.unwrap_or(match input_format {
            InputFormat::Json => OutputFormat::Json,
            InputFormat::Text => OutputFormat::Text,
        });
        match output_format {
            OutputFormat::JsonPretty => serde_json::to_writer_pretty(std::io::stdout(), &expr)?,
            OutputFormat::Json => serde_json::to_writer(std::io::stdout(), &expr)?,
            OutputFormat::Text => print!("{}", expr.to_text()?),
            OutputFormat::Sql => {
                let sql_ast = expr.to_sql_ast()?;
                // `print!`, not `println!`: the trailing newline is emitted
                // once for every format by the `println!()` below.
                print!("{}", sql_ast);
            }
            OutputFormat::Ducksql => print!("{}", expr.to_ducksql()?),
        }
        println!();
        Ok(())
    }
}

fn read_stdin() -> Result<String> {
    let mut buf = String::new();
    std::io::stdin().read_to_string(&mut buf)?;
    Ok(buf)
}
