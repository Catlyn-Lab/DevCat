// `node --experimental-strip-types src/features/query/statements.check.ts`: which statements a
// read-only connection blocks and production asks about, whatever their comments and strings say.
// Runs under plain Node (type stripping): no node:* imports, no @types/node.
import { isRisky, isWrite, splitSql, stripSql } from "./statements.ts";

function eq(actual: unknown, expected: unknown, what: string) {
  if (actual !== expected) throw new Error(`${what}\n  expected ${String(expected)}\n  actual   ${String(actual)}`);
}

eq(isRisky("-- cleanup\ndelete from t", "postgres"), true, "a leading line comment doesn't hide the delete");
eq(isRisky("/* tidy */ drop table t", "postgres"), true, "a leading block comment doesn't hide the drop");
eq(isRisky("delete from t -- where id = 1", "postgres"), true, "a commented WHERE is no WHERE");
eq(isRisky("update t set a = 1 /* where id = 1 */", "mssql"), true, "a WHERE in a block comment is none");
eq(isRisky("update t set note = 'where'", "sqlite"), true, "a WHERE in a string is none");
eq(isRisky("delete from t where note = '-- x'", "postgres"), false, "-- in a string is no comment");
eq(isRisky("delete from t where a = '/*' or b = '*/'", "postgres"), false, "nor is /* in one");
eq(isRisky("update t set a = 'it\\'s -- x' where id = 1", "mysql"), false, "MySQL's backslash escapes");
eq(isRisky("# note\ndelete from t", "mysql"), true, "MySQL's # comment");
eq(isRisky("/*!40000 drop table t */", "mysql"), true, "MySQL runs /*! */");
eq(isRisky("alter table t -- x\n drop column a", "postgres"), true, "alter … drop across a comment");
eq(isRisky("select 1 -- drop table t", "postgres"), false, "a comment alone drops nothing");
eq(isWrite("-- x\ninsert into t values (1)", "postgres"), true, "a commented write is a write");
eq(isWrite("select * from t", "postgres"), false, "a select is not");
eq(stripSql("select $$ -- delete $$, \"a--b\"", "postgres"), "select '', \"\"", "quoted text is emptied");
eq(isRisky("delete from t /* a /* b */ where id = 1 */", "postgres"), true, "Postgres nests block comments");
eq(isRisky("update t set a = 1 /* /* */ where id = 1 */", "mssql"), true, "SQL Server nests them too");
eq(isRisky("delete from t /* a /* b */ where id = 1", "mysql"), false, "MySQL doesn't");
eq(splitSql("select 1 /* /* */ ; */; select 2", "postgres").length, 2, "no split inside a nested comment");
console.log("statements: ok");
