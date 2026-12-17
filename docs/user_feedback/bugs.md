# User-reported bugs

Append-only. Add new entries at the end. Do not edit an earlier raw block.

Heading: `## YYYY-MM-DDTHH:MM:SS+08:00` (Asia/Shanghai).

**Source**: `chat` or an issue URL.

**Raw**: the user's words. When the message is not entirely in English, the same block continues after a blank line with `English:` and the translation. Passwords and tokens are `<redacted>`.

Workflow: [docs/en/workflows/user-feedback.md](../en/workflows/user-feedback.md). Proposals: [docs/sbfp_logs.md](../sbfp_logs.md).

## 2026-12-17T09:16:12+08:00

**Source**: chat

**Raw**:

try to connect to rusql through VSCode DataGrip, but failed and get error logs: 

[1797415525983] INFO  (ext): EXECUTING COMMAND => sqltools.selectConnection
[1797415525984] INFO  (ext): EXECUTING COMMAND => sqltools.getConnections
[1797415525985] INFO  (ls): REQUEST RECEIVED => connection/GetConnectionsRequest
[1797415525986] INFO  (ext): EXECUTING COMMAND => sqltools.getConnections
[1797415525986] INFO  (ls): REQUEST RECEIVED => connection/GetConnectionsRequest
[1797415525988] INFO  (ls): REQUEST RECEIVED => connection/GetConnectionPasswordRequest
[1797415527951] INFO  (ls): REQUEST RECEIVED => connection/ConnectRequest
[1797415527953] INFO  (ls): Connection instance created for rusql.
    ns: "conn-manager"
Ignoring invalid configuration option passed to Connection: authProtocol. This is currently a warning, but in future versions of MySQL2, an error will be thrown if you pass an invalid configuration option to a Connection
Ignoring invalid configuration option passed to Connection: enableSsl. This is currently a warning, but in future versions of MySQL2, an error will be thrown if you pass an invalid configuration option to a Connection
[1797415527985] ERROR (ls): {"code":-1,"data":{"driver":"MySQL","driverOptions":{"mysqlOptions":{"authProtocol":"default","enableSsl":"Disabled"}}},"name":"Error"}
    ns: "conn"
[1797415527986] ERROR (ls): Connecting error: {"code":-1,"data":{"driver":"MySQL","driverOptions":{"mysqlOptions":{"authProtocol":"default","enableSsl":"Disabled"}}},"name":"Error"}
    ns: "conn-manager"
[1797415527988] ERROR (ls): Open connection error
    ns: "conn-manager"
[1797415528002] ERROR (ext): ERROR: Error opening connection AuthPluginMoreData received but no auth plugin instance found, {"code":-1,"data":{"driver":"MySQL","driverOptions":{"mysqlOptions":{"authProtocol":"default","enableSsl":"Disabled"}}}}
    ns: "error-handler"
[1797469712250] INFO  (ext): EXECUTING COMMAND => sqltools.openEditConnectionScreen
[1797469712266] INFO  (ext): EXECUTING COMMAND => sqltools.getConnections
[1797469712306] INFO  (ls): REQUEST RECEIVED => connection/GetConnectionsRequest
[1797469712384] INFO  (ext): getting extension bshashikiran.vscode-datagrip-driver-mysql information.
    ns: "ext-util"
[1797469712385] INFO  (ext): loaded extension information bshashikiran.vscode-datagrip-driver-mysql for driver MySQL/MariaDB/TiDB.
    ns: "ext-util"
[1797469722401] INFO  (ext): EXECUTING COMMAND => sqltools.testConnection
[1797469722405] INFO  (ls): REQUEST RECEIVED => connection/GetConnectionPasswordRequest
[1797469727394] INFO  (ls): REQUEST RECEIVED => connection/TestConnectionRequest
Ignoring invalid configuration option passed to Connection: authProtocol. This is currently a warning, but in future versions of MySQL2, an error will be thrown if you pass an invalid configuration option to a Connection
Ignoring invalid configuration option passed to Connection: enableSsl. This is currently a warning, but in future versions of MySQL2, an error will be thrown if you pass an invalid configuration option to a Connection
[1797469727481] ERROR (ls): {"code":-1,"data":{"driver":"MySQL","driverOptions":{"mysqlOptions":{"authProtocol":"default","enableSsl":"Disabled"}}},"name":"Error"}
    ns: "conn"

## 2026-12-17T10:42:00+08:00

**Source**: chat

**Raw**:

when click on the connection, I got error message: 

Request connection/GetChildrenForTreeItemRequest failed with message: unknown column 'catalog_name'

## 2026-12-17T11:21:00+08:00

**Source**: chat

**Raw**:

now click the connection, it shows database 'rusql', and there are tables, views, functions and procedures. click any one of these, got error message: 

Request connection/GetChildrenForTreeItemRequest failed with message: Unknown function 'UPPER' in functional index

## 2026-12-17T11:53:00+08:00

**Source**: chat

**Raw**:

after create database 'appdb' and table 'users' under database appdb, click Columns of table 'users', got error messages: 

Request connection/GetChildrenForTreeItemRequest failed with message: You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'CHARACTER SET utf8) AS "detail", C.TABLE_CATALOG AS "catalog", C.TABLE_SCHEMA AS' at line 1

## 2026-12-17T13:12:00+08:00

**Source**: chat

**Raw**:

when click "Show Table Records" on table users, it hang and got error message: 

Request connection/GetChildrenForTreeItemRequest failed with message: unsupported SELECT expression: Value(DoubleQuotedString("name"))

Execute query error Cannot read properties of undefined (reading 'total')
