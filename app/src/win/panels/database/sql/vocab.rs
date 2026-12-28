//! The vocabulary of each dialect: reserved words, statement starters, data types and built-in
//! functions.

use ide_db::DbDriver as D;

pub struct Function {
    pub name: &'static str,
    /// Parameters as the list shows them, without parentheses.
    pub params: &'static str,
    pub returns: &'static str,
    pub aggregate: bool,
}

const RESERVED: &str = "ALL AND ANY AS ASC BETWEEN BY CASE CAST CHECK COLLATE COLUMN CONSTRAINT CREATE CROSS CURRENT_DATE \
    CURRENT_TIME CURRENT_TIMESTAMP DEFAULT DELETE DESC DISTINCT DROP ELSE END EXCEPT EXISTS FALSE FETCH \
    FOR FOREIGN FROM FULL GRANT GROUP HAVING IN INNER INSERT INTERSECT INTO IS JOIN LEFT LIKE LIMIT \
    NATURAL NOT NULL OFFSET ON OR ORDER OUTER PRIMARY REFERENCES RIGHT SELECT SET TABLE THEN TO TRUE \
    UNION UNIQUE UPDATE USING VALUES WHEN WHERE WINDOW WITH";

const SNOWFLAKE_RESERVED: &str = "ACCOUNT ALTER ASOF CONNECT CONNECTION CURRENT CURRENT_USER DATABASE FOLLOWING GSCLUSTER ILIKE \
    INCREMENT ISSUE LATERAL LOCALTIME LOCALTIMESTAMP MATCH_RECOGNIZE MINUS OF ORGANIZATION PIVOT QUALIFY \
    REGEXP REVOKE RLIKE ROW ROWS SAMPLE SCHEMA SOME START TABLESAMPLE TRIGGER TRY_CAST UNPIVOT VIEW \
    WHENEVER";

const SQLSERVER_RESERVED: &str = "ADD ALTER AUTHORIZATION BACKUP BEGIN BREAK BROWSE BULK CASCADE CHECKPOINT CLOSE CLUSTERED COMMIT \
    COMPUTE CONTAINS CONTAINSTABLE CONTINUE CURRENT CURRENT_USER CURSOR DATABASE DBCC DEALLOCATE DECLARE \
    DENY DISK DISTRIBUTED DOUBLE DUMP ERRLVL ESCAPE EXEC EXECUTE EXIT EXTERNAL FILE FILLFACTOR FREETEXT \
    FREETEXTTABLE FUNCTION GOTO HOLDLOCK IDENTITY IDENTITY_INSERT IDENTITYCOL IF INDEX KEY KILL LINENO \
    LOAD MERGE NATIONAL NOCHECK NONCLUSTERED OF OFF OFFSETS OPEN OPENDATASOURCE OPENQUERY OPENROWSET \
    OPENXML OPTION OVER PERCENT PIVOT PLAN PRECISION PRINT PROC PROCEDURE PUBLIC RAISERROR READ READTEXT \
    RECONFIGURE REPLICATION RESTORE RESTRICT RETURN REVERT REVOKE ROLLBACK ROWCOUNT ROWGUIDCOL RULE SAVE \
    SCHEMA SECURITYAUDIT SESSION_USER SETUSER SHUTDOWN SOME STATISTICS SYSTEM_USER TABLESAMPLE TEXTSIZE \
    TOP TRAN TRANSACTION TRIGGER TRUNCATE TSEQUAL UNPIVOT UPDATETEXT USE USER VARYING VIEW WAITFOR WHILE \
    WITHIN WRITETEXT";

const CLAUSE: &str = "SELECT FROM WHERE GROUP ORDER HAVING LIMIT OFFSET UNION INTERSECT EXCEPT JOIN INNER LEFT RIGHT FULL \
    CROSS NATURAL OUTER ON USING SET VALUES RETURNING INTO WINDOW FETCH FOR LATERAL AS WITH UPDATE \
    DELETE INSERT AND OR NOT WHEN THEN ELSE END CASE BY ASC DESC IS IN LIKE ILIKE BETWEEN EXISTS NULL \
    STRAIGHT_JOIN";

fn has(list: &str, upper: &str) -> bool {
    list.split(' ').any(|w| w == upper)
}

pub fn reserved(word: &str, d: D) -> bool {
    let w = word.to_uppercase();
    has(RESERVED, &w) || d == D::Snowflake && has(SNOWFLAKE_RESERVED, &w) || d == D::SqlServer && has(SQLSERVER_RESERVED, &w)
}

/// Words that end a table alias or an expression.
pub fn clause_word(upper: &str) -> bool {
    has(CLAUSE, upper)
}

const COMMON_STARTERS: &[&str] = &["SELECT", "INSERT INTO", "UPDATE", "DELETE FROM", "WITH", "CREATE TABLE", "CREATE INDEX", "CREATE VIEW", "ALTER TABLE", "DROP TABLE", "DROP VIEW", "DROP INDEX", "EXPLAIN", "BEGIN", "COMMIT", "ROLLBACK"];

pub fn starters(d: D) -> Vec<&'static str> {
    let own: &[&str] = match d {
        D::Clickhouse => return vec!["SELECT", "INSERT INTO", "WITH", "CREATE TABLE", "CREATE VIEW", "CREATE MATERIALIZED VIEW", "CREATE DATABASE", "ALTER TABLE", "DROP TABLE", "DROP VIEW", "DROP DATABASE", "RENAME TABLE", "TRUNCATE TABLE", "EXPLAIN", "SHOW DATABASES", "SHOW TABLES", "SHOW CREATE TABLE", "DESCRIBE TABLE", "USE", "SET", "OPTIMIZE TABLE"],
        D::Snowflake => return vec!["SELECT", "INSERT INTO", "UPDATE", "DELETE FROM", "MERGE INTO", "WITH", "CREATE TABLE", "CREATE OR REPLACE TABLE", "CREATE OR REPLACE VIEW", "CREATE VIEW", "CREATE SCHEMA", "CREATE DATABASE", "CREATE STAGE", "CREATE FILE FORMAT", "CREATE SEQUENCE", "CREATE OR REPLACE FUNCTION", "CREATE OR REPLACE PROCEDURE", "ALTER TABLE", "ALTER SESSION SET", "ALTER WAREHOUSE", "DROP TABLE", "DROP VIEW", "UNDROP TABLE", "TRUNCATE TABLE", "COPY INTO", "PUT", "GET", "LIST", "REMOVE", "CALL", "EXECUTE IMMEDIATE", "USE DATABASE", "USE SCHEMA", "USE WAREHOUSE", "USE ROLE", "SHOW TABLES", "SHOW VIEWS", "SHOW SCHEMAS", "SHOW DATABASES", "SHOW WAREHOUSES", "SHOW PARAMETERS", "DESCRIBE TABLE", "EXPLAIN", "GRANT", "REVOKE", "SET", "UNSET", "BEGIN", "COMMIT", "ROLLBACK"],
        D::Jdbc => &[],
        D::Sqlite => &["PRAGMA", "VACUUM", "ATTACH DATABASE", "REPLACE INTO", "CREATE TRIGGER"],
        D::Mysql => &["SHOW TABLES", "SHOW CREATE TABLE", "DESCRIBE", "TRUNCATE TABLE", "REPLACE INTO", "USE", "CREATE DATABASE", "START TRANSACTION"],
        D::Oracle => &["TRUNCATE TABLE", "MERGE INTO", "CREATE SEQUENCE", "CREATE OR REPLACE PROCEDURE", "CREATE OR REPLACE FUNCTION", "CREATE OR REPLACE TRIGGER", "CREATE OR REPLACE VIEW", "ALTER SESSION SET", "GRANT", "REVOKE"],
        D::Postgres | D::SqlServer => &["TRUNCATE", "CREATE SCHEMA", "CREATE FUNCTION", "CREATE MATERIALIZED VIEW", "SET search_path TO", "COPY", "ANALYZE", "VACUUM"],
    };
    [COMMON_STARTERS, own].concat()
}

pub fn types(d: D) -> &'static [&'static str] {
    match d {
        D::Jdbc => &["INTEGER", "BIGINT", "DECIMAL", "DOUBLE PRECISION", "VARCHAR", "BOOLEAN", "DATE", "TIME", "TIMESTAMP"],
        D::Snowflake => &["NUMBER", "INTEGER", "BIGINT", "FLOAT", "DOUBLE", "VARCHAR", "STRING", "TEXT", "BOOLEAN", "DATE", "TIME", "TIMESTAMP", "TIMESTAMP_NTZ", "TIMESTAMP_LTZ", "TIMESTAMP_TZ", "VARIANT", "OBJECT", "ARRAY", "BINARY", "GEOGRAPHY", "GEOMETRY", "VECTOR", "DECIMAL", "NUMERIC", "SMALLINT", "REAL", "CHAR", "DATETIME", "DECFLOAT"],
        D::Sqlite => &["INTEGER", "TEXT", "REAL", "BLOB", "NUMERIC", "BOOLEAN", "DATETIME"],
        D::Postgres => &["integer", "bigint", "smallint", "serial", "bigserial", "text", "varchar", "char", "boolean", "numeric", "real", "double precision", "date", "timestamp", "timestamptz", "time", "interval", "uuid", "json", "jsonb", "bytea"],
        D::Mysql => &["INT", "BIGINT", "SMALLINT", "TINYINT", "VARCHAR", "CHAR", "TEXT", "LONGTEXT", "DECIMAL", "DOUBLE", "FLOAT", "DATE", "DATETIME", "TIMESTAMP", "TIME", "JSON", "BLOB", "BOOLEAN", "ENUM"],
        D::SqlServer => &["INT", "BIGINT", "SMALLINT", "TINYINT", "VARCHAR", "NVARCHAR", "CHAR", "NCHAR", "TEXT", "NTEXT", "DECIMAL", "FLOAT", "REAL", "DATE", "DATETIME", "DATETIME2", "TIME", "UNIQUEIDENTIFIER", "BIT", "VARBINARY", "XML"],
        D::Clickhouse => &["UInt64", "UInt32", "UInt16", "UInt8", "Int64", "Int32", "Float64", "Float32", "Decimal", "String", "FixedString", "Bool", "Date", "Date32", "DateTime", "DateTime64", "UUID", "IPv4", "IPv6", "Array", "Tuple", "Map", "Nullable", "LowCardinality", "JSON"],
        D::Oracle => &["NUMBER", "NUMBER(10)", "NUMBER(19, 4)", "INTEGER", "BINARY_FLOAT", "BINARY_DOUBLE", "VARCHAR2(255)", "VARCHAR2(4000)", "NVARCHAR2(255)", "CHAR(1)", "CLOB", "NCLOB", "BLOB", "RAW(16)", "DATE", "TIMESTAMP", "TIMESTAMP WITH TIME ZONE", "TIMESTAMP WITH LOCAL TIME ZONE", "INTERVAL DAY TO SECOND", "INTERVAL YEAR TO MONTH", "ROWID", "XMLTYPE", "BOOLEAN"],
    }
}

/// `name|parameters|result|a`, the last one for aggregates.
const COMMON: &str = "\
count|*|bigint|a
sum|expr||a
avg|expr||a
min|expr||a
max|expr||a
coalesce|value, ...|
nullif|a, b|
lower|text|text
upper|text|text
length|text|integer
trim|text|text
replace|text, from, to|text
substr|text, start, length|text
abs|number|
round|number, digits|
cast|expr AS type|";

fn own(d: D) -> &'static str {
    match d {
        D::Jdbc => "",
        D::Snowflake => "\
listagg|expr, delimiter|varchar|a
array_agg|expr|array|a
object_agg|key, value|object|a
count_if|condition|number|a
approx_count_distinct|expr|number|a
any_value|expr||a
median|expr||a
iff|condition, then, else|
ifnull|a, b|
nvl|a, b|
nvl2|expr, not_null, null|
zeroifnull|expr|
decode|expr, search, result, ...|
try_cast|expr AS type|
to_varchar|expr, format|varchar
to_number|expr, format|number
to_date|expr, format|date
to_timestamp|expr, format|timestamp
try_to_number|expr|number
try_to_date|expr|date
current_date||date
current_timestamp||timestamp_ltz
current_user||varchar
current_role||varchar
current_warehouse||varchar
current_database||varchar
current_schema||varchar
dateadd|part, value, date|
datediff|part, start, end|number
date_trunc|part, date|
date_part|part, date|number
last_day|date, part|date
convert_timezone|source_tz, target_tz, timestamp|
concat|value, ...|varchar
concat_ws|separator, value, ...|varchar
split|text, separator|array
split_part|text, delimiter, part|varchar
regexp_replace|subject, pattern, replacement|varchar
regexp_substr|subject, pattern|varchar
regexp_like|subject, pattern|boolean
startswith|text, prefix|boolean
contains|text, search|boolean
ilike|subject, pattern|boolean
parse_json|text|variant
try_parse_json|text|variant
to_json|variant|varchar
object_construct|key, value, ...|object
array_construct|value, ...|array
array_size|array|number
array_contains|value, array|boolean
get|variant, key_or_index|variant
get_path|variant, path|variant
flatten|input => expr|
typeof|variant|varchar
row_number||number
rank||number
dense_rank||number
lag|expr, offset, default|
lead|expr, offset, default|
first_value|expr|
last_value|expr|
hash|expr, ...|number
md5|text|varchar
sha2|text, digest_size|varchar
uuid_string||varchar
seq4||number
uniform|min, max, gen|
random||number
generator|rowcount => n|
result_scan|query_id|
last_query_id||varchar
get_ddl|object_type, name|varchar
system$wait|amount, unit|varchar
to_variant|expr|variant
to_array|expr|array
to_object|expr|object
to_boolean|expr|boolean
to_double|expr|float
to_time|expr, format|time
try_to_timestamp|expr|timestamp
object_keys|object|array
array_to_string|array, separator|varchar
array_distinct|array|array
endswith|text, suffix|boolean
charindex|search, text|number
equal_null|a, b|boolean
div0|dividend, divisor|number
ratio_to_report|expr|number
conditional_true_event|condition|number
sysdate||timestamp_ntz
current_account||varchar
current_region||varchar
current_session||varchar",
        D::Sqlite => "\
group_concat|expr, separator|text|a
ifnull|a, b|
iif|cond, then, else|
instr|text, search|integer
printf|format, ...|text
date|time, modifier...|text
datetime|time, modifier...|text
strftime|format, time, modifier...|text
julianday|time|real
json_extract|json, path|
json_object|key, value, ...|text
random||integer
typeof|expr|text
last_insert_rowid||integer
total|expr|real|a",
        D::Postgres => "\
string_agg|expr, delimiter|text|a
array_agg|expr|anyarray|a
json_agg|expr|json|a
jsonb_agg|expr|jsonb|a
bool_and|expr|boolean|a
bool_or|expr|boolean|a
now||timestamptz
current_date||date
date_trunc|field, source|timestamp
extract|field FROM source|numeric
age|timestamp, timestamp|interval
to_char|value, format|text
to_timestamp|text, format|timestamptz
concat|value, ...|text
concat_ws|separator, value, ...|text
split_part|text, delimiter, n|text
regexp_replace|text, pattern, replacement|text
position|substring IN text|integer
greatest|value, ...|
least|value, ...|
gen_random_uuid||uuid
jsonb_build_object|key, value, ...|jsonb
json_build_object|key, value, ...|json
unnest|anyarray|setof
generate_series|start, stop, step|setof
row_number||bigint
rank||bigint
dense_rank||bigint
lag|value, offset, default|
lead|value, offset, default|
pg_size_pretty|bigint|text",
        D::Mysql => "\
group_concat|expr SEPARATOR ','|text|a
ifnull|a, b|
if|cond, then, else|
concat|value, ...|text
concat_ws|separator, value, ...|text
now||datetime
curdate||date
date_format|date, format|text
date_add|date, INTERVAL n unit|datetime
date_sub|date, INTERVAL n unit|datetime
datediff|a, b|int
unix_timestamp|date|bigint
from_unixtime|seconds|datetime
json_extract|json, path|
json_object|key, value, ...|json
json_arrayagg|expr|json|a
greatest|value, ...|
least|value, ...|
uuid||varchar
last_insert_id||bigint
row_number||bigint
rank||bigint",
        D::SqlServer => "\
getdate||datetime
getutcdate||datetime
dateadd|part, n, date|datetime
datediff|part, a, b|int
isnull|a, b|
iif|cond, then, else|
concat|value, ...|text
format|value, format|text
newid||uniqueidentifier
row_number||bigint
rank||bigint",
        D::Clickhouse => "\
count|*|UInt64|a
sum|expr||a
avg|expr|Float64|a
min|expr||a
max|expr||a
uniq|expr|UInt64|a
uniqExact|expr|UInt64|a
groupArray|expr|Array|a
argMax|arg, value||a
coalesce|value, ...|
ifNull|a, b|
nullIf|a, b|
lower|text|String
upper|text|String
length|value|UInt64
concat|value, ...|String
substring|text, start, length|String
replaceAll|text, pattern, replacement|String
abs|number|
round|number, digits|
toString|expr|String
toUInt64|expr|UInt64
toDate|expr|Date
toDateTime|expr|DateTime
toStartOfDay|datetime|DateTime
now||DateTime
today||Date
arrayJoin|array|
tuple|value, ...|Tuple
cast|expr AS type|",
        D::Oracle => "\
nvl|expr, replacement|
nvl2|expr, value_if_not_null, value_if_null|
decode|expr, search, result, ..., default|
greatest|value, ...|
least|value, ...|
instr|text, substring, position, occurrence|number
translate|text, from, to|
lpad|text, length, pad|
rpad|text, length, pad|
regexp_replace|text, pattern, replacement, position, occurrence|
regexp_like|text, pattern|boolean
to_char|value, format|varchar2
to_date|text, format|date
to_number|text, format|number
trunc|date_or_number, format|
add_months|date, months|date
months_between|date, date|number
last_day|date|date
next_day|date, weekday|date
sysdate||date
systimestamp||timestamp with time zone
extract|field FROM source|number
listagg|expr, delimiter ON OVERFLOW TRUNCATE|varchar2|a
row_number||number
rank||number
dense_rank||number
lag|value, offset, default|
lead|value, offset, default|
raise_application_error|code, message|
sys_context|namespace, parameter|varchar2",
    }
}

pub fn functions(d: D) -> impl Iterator<Item = Function> {
    // ClickHouse has its own spelling of the common ones.
    let common = if d == D::Clickhouse { "" } else { COMMON };
    common.lines().chain(own(d).lines()).map(|l| {
        let mut p = l.split('|');
        let mut next = || p.next().unwrap_or_default();
        Function { name: next(), params: next(), returns: next(), aggregate: next() == "a" }
    })
}
