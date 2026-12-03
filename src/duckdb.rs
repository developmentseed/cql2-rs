use crate::{sql::func, Error, Expr, ToSqlAst};
use sqlparser::ast::{
    visit_expressions_mut, Expr as SqlExpr, Function, FunctionArg, FunctionArgExpr,
    FunctionArguments, Ident, ObjectName,
};
use std::ops::ControlFlow;

/// A DuckDB function, named by a literal.
///
/// [`func`] rejects an empty name, which none of these are.
fn list_fn(name: &'static str, args: Vec<SqlExpr>) -> SqlExpr {
    func(name, args).expect("a literal function name is never empty")
}

/// The two plain arguments of a function call.
fn unnamed_args(function: &Function) -> Option<[SqlExpr; 2]> {
    let FunctionArguments::List(list) = &function.args else {
        return None;
    };
    list.args
        .iter()
        .map(|arg| match arg {
            FunctionArg::Unnamed(FunctionArgExpr::Expr(expr)) => Some(expr.clone()),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()?
        .try_into()
        .ok()
}

/// Whether an operation binds as tightly as `/`, so it needs no parentheses on its left.
fn binds_like_division(expr: &SqlExpr) -> bool {
    matches!(
        expr,
        SqlExpr::BinaryOp {
            op: sqlparser::ast::BinaryOperator::Multiply
                | sqlparser::ast::BinaryOperator::Divide
                | sqlparser::ast::BinaryOperator::Modulo,
            ..
        }
    )
}

fn wrap(expr: SqlExpr) -> SqlExpr {
    SqlExpr::Nested(Box::new(expr))
}

/// Trait for generating SQL for DuckDB with Spatial Extension
pub trait ToDuckSQL {
    /// Convert Expression to SQL for DuckDB with Spatial Extension
    fn to_ducksql(&self) -> Result<String, Error>;
}

impl ToDuckSQL for Expr {
    /// Converts this expression to DuckDB SQL.
    /// WARNING: This is an experimental feature subject to change!
    ///
    /// # Examples
    ///
    /// ```
    /// use cql2::Expr;
    /// use cql2::ToDuckSQL;
    ///
    /// let expr = Expr::Bool(true);
    /// assert_eq!(expr.to_ducksql().unwrap(), "true");
    /// ```
    /// ```
    /// use cql2::Expr;
    /// use cql2::ToDuckSQL;
    ///
    /// let expr: Expr = "s_intersects(geom, POINT(0 0)) and foo >= 1 and bar='baz' and TIMESTAMP('2020-01-01 00:00:00Z') >= BoRk and DATE('2020-01-01') > b and q = 'hello World!'".parse().unwrap();
    /// assert_eq!(expr.to_ducksql().unwrap(), "st_intersects(geom, st_geomfromtext('POINT(0 0)')) AND foo >= 1 AND bar = 'baz' AND CAST('2020-01-01T00:00:00Z' AS TIMESTAMP WITH TIME ZONE) >= \"BoRk\" AND CAST('2020-01-01' AS DATE) > b AND q = 'hello World!'");
    /// ```
    /// ```
    /// use cql2::Expr;
    /// use cql2::ToDuckSQL;
    ///
    /// let expr: Expr = "t_overlaps(interval(a,'2020-01-01T00:00:00Z'),interval('2020-01-01T00:00:00Z','2020-02-01T00:00:00Z'))".parse().unwrap();
    /// assert_eq!(expr.to_ducksql().unwrap(), "(a < CAST('2020-01-01T00:00:00Z' AS TIMESTAMP WITH TIME ZONE) AND CAST('2020-01-01T00:00:00Z' AS TIMESTAMP WITH TIME ZONE) < CAST('2020-01-01T00:00:00Z' AS TIMESTAMP WITH TIME ZONE) AND CAST('2020-01-01T00:00:00Z' AS TIMESTAMP WITH TIME ZONE) < CAST('2020-02-01T00:00:00Z' AS TIMESTAMP WITH TIME ZONE))");
    /// ```
    /// ```
    /// use cql2::Expr;
    /// use cql2::ToDuckSQL;
    ///
    /// let expr: Expr = "t_overlaps(interval(a,b),interval('2020-01-01T00:00:00Z','2020-02-01T00:00:00Z'))".parse().unwrap();
    /// assert_eq!(expr.to_ducksql().unwrap(), "(a < CAST('2020-01-01T00:00:00Z' AS TIMESTAMP WITH TIME ZONE) AND CAST('2020-01-01T00:00:00Z' AS TIMESTAMP WITH TIME ZONE) < b AND b < CAST('2020-02-01T00:00:00Z' AS TIMESTAMP WITH TIME ZONE))");
    /// ```
    fn to_ducksql(&self) -> Result<String, Error> {
        let mut ast = self.to_sql_ast()?;
        let _ = visit_expressions_mut(&mut ast, |expr| {
            if let SqlExpr::BinaryOp { op, right, left } = expr {
                match *op {
                    sqlparser::ast::BinaryOperator::AtArrow => {
                        *expr = list_fn("list_has_all", vec![*left.clone(), *right.clone()]);
                    }
                    sqlparser::ast::BinaryOperator::ArrowAt => {
                        *expr = list_fn("list_has_all", vec![*right.clone(), *left.clone()]);
                    }
                    sqlparser::ast::BinaryOperator::PGOverlap => {
                        *expr = list_fn("list_has_any", vec![*left.clone(), *right.clone()]);
                    }
                    _ => {}
                }
            } else if let SqlExpr::Function(function) = expr {
                if function.name.to_string() == "unaccent" {
                    function.name = ObjectName::from(Ident::new("strip_accents"));
                } else if function.name.to_string() == "div" {
                    // DuckDB has no `div`. Its `/` divides as floats, and `trunc` rounds toward
                    // zero as `div` does: `-5 div 2` is `-2`, where `floor` would give `-3`.
                    if let Some([left, right]) = unnamed_args(function) {
                        let left = match left {
                            SqlExpr::BinaryOp { .. } if !binds_like_division(&left) => wrap(left),
                            left => left,
                        };
                        let right = match right {
                            right @ SqlExpr::BinaryOp { .. } => wrap(right),
                            right => right,
                        };
                        *expr = list_fn(
                            "trunc",
                            vec![SqlExpr::BinaryOp {
                                left: Box::new(left),
                                op: sqlparser::ast::BinaryOperator::Divide,
                                right: Box::new(right),
                            }],
                        );
                    }
                }
            }
            ControlFlow::<()>::Continue(())
        });

        Ok(ast.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::ToDuckSQL;
    use crate::Expr;

    #[test]
    fn test_to_ducksql() {
        let expr: Expr = "foo = 1".parse().unwrap();
        assert_eq!(expr.to_ducksql().unwrap(), "foo = 1");
    }

    #[test]
    fn test_array_ops() {
        let expr: Expr = "a_contains(foo, bar)".parse().unwrap();
        assert_eq!(expr.to_ducksql().unwrap(), "list_has_all(foo, bar)");
    }

    #[test]
    fn accenti_uses_duckdbs_function() {
        let expr: Expr = "ACCENTI(foo) = 'Zoe'".parse().unwrap();
        assert_eq!(expr.to_ducksql().unwrap(), "strip_accents(foo) = 'Zoe'");
    }

    #[test]
    fn div_truncates_a_division() {
        for (filter, sql) in [
            ("x = a div b", "x = trunc(a / b)"),
            ("x = (a + 1) div b", "x = trunc((a + 1) / b)"),
            ("x = a * 2 div b", "x = trunc(a * 2 / b)"),
            ("x = a div (b * 2)", "x = trunc(a / (b * 2))"),
        ] {
            let expr: Expr = filter.parse().unwrap();
            assert_eq!(expr.to_ducksql().unwrap(), sql, "{filter}");
        }
    }
}
