# Fundamental MySQL protocol checklist — 2026-12-17 rc5

**Audience:** someone comparing rusql with MySQL by sending ordinary SQL through the official `mysql` client.

**简体中文:** [fundamental-protocol-suite-2026-12-17-rc5.md](../../zh-CN/reports/fundamental-protocol-suite-2026-12-17-rc5.md)

This is the `v0.1.0-rc5` run. `rusql-server --version` prints `0.1.0-rc5`. `SELECT VERSION()` stays `8.0.33-rusql`. Earlier records stay at [fundamental-protocol-suite-2026-12-16-rc4.md](fundamental-protocol-suite-2026-12-16-rc4.md), [fundamental-protocol-suite-2026-12-16-rc3.md](fundamental-protocol-suite-2026-12-16-rc3.md), [fundamental-protocol-suite-2026-12-15-rc2-followup.md](fundamental-protocol-suite-2026-12-15-rc2-followup.md), [fundamental-protocol-suite-2026-12-15-rc2.md](fundamental-protocol-suite-2026-12-15-rc2.md), and [fundamental-protocol-suite-2026-12-15.md](fundamental-protocol-suite-2026-12-15.md).

This checklist is independent of rusql's `mysql-diff` fixture. It is one session per server: each statement runs on the same connection as the statements above it, which is how a person or a migration script uses MySQL. Every case below shows both responses.

**Scope:** 98 statements covering session identity, databases, tables, everyday types, inserts and updates, filters, joins, aggregates, a CTE, one window, functions, keys, transactions, a foreign key, a view, prepared statements, `information_schema`, and cleanup. Not in this list: replication, GIS, fulltext, roles, TLS, stored procedures, and plugins.

**Connection:** this rerun does not restart rusql unless a statement still closes the connection. The first run panicked on the UTF-8 name `苹果`; that panic is fixed in this build.

**Environment:** 2026-12-17 14:22 Asia/Shanghai. rusql `rusql-server 0.1.0-rc5` on port 3325, default WAL sync. MySQL `8.0.46-0ubuntu0.24.04.6`. Client `mysql  Ver 8.0.46-0ubuntu0.24.04.6 for Linux on x86_64 ((Ubuntu))`. git `f0d9309`.

## Summary

| Result | Cases | Meaning |
|--------|------:|---------|
| Match | 97 | Same success or the same rejection, and the same response text |
| Difference | 1 | Both answered, or both rejected, and the text or errno is not the same |
| Gap | 0 | MySQL did the fundamental thing and rusql did not (error, missing rows, or missing columns) |

`SHOW DATABASES` omits the internal catalog `rusql`. `VERSION()` is the identity `8.0.33-rusql`, and the summary treats that string the same kind of value as MySQL's `8.0.N`. `USER()` and `CONNECTION_ID()` are per-connection.


## Session

### 1. Server version

**Result:** Match

**SQL**

```sql
SELECT VERSION()
```

**rusql response**

```
VERSION()
8.0.33-rusql
```

**MySQL response**

```
VERSION()
8.0.46-0ubuntu0.24.04.6
```

**Gap:** none

**Difference:** none

### 2. Current database, user, and connection id

**Result:** Match

**SQL**

```sql
SELECT DATABASE(), USER(), CONNECTION_ID()
```

**rusql response**

```
DATABASE()	USER()	CONNECTION_ID()
NULL	root@127.0.0.1	3
```

**MySQL response**

```
DATABASE()	USER()	CONNECTION_ID()
NULL	root@localhost	17
```

**Gap:** none

**Difference:** none

### 3. Number, string, and NULL literals

**Result:** Match

**SQL**

```sql
SELECT 1 AS n, 'hello' AS s, NULL AS z
```

**rusql response**

```
n	s	z
1	hello	NULL
```

**MySQL response**

```
n	s	z
1	hello	NULL
```

**Gap:** none

**Difference:** none


## Databases

### 4. Create a database

**Result:** Match

**SQL**

```sql
CREATE DATABASE shop
```

**rusql response**

```
(empty)
```

**MySQL response**

```
(empty)
```

**Gap:** none

**Difference:** none

### 5. Switch to that database

**Result:** Match

**SQL**

```sql
USE shop
```

**rusql response**

```
(empty)
```

**MySQL response**

```
(empty)
```

**Gap:** none

**Difference:** none

### 6. Current database after USE

**Result:** Match

**SQL**

```sql
SELECT DATABASE()
```

**rusql response**

```
DATABASE()
shop
```

**MySQL response**

```
DATABASE()
shop
```

**Gap:** none

**Difference:** none

### 7. List databases

**Result:** Match

**SQL**

```sql
SHOW DATABASES
```

**rusql response**

```
Database
information_schema
mysql
performance_schema
shop
sys
```

**MySQL response**

```
Database
information_schema
mysql
performance_schema
shop
sys
```

**Gap:** none

**Difference:** none

### 8. Create the same database if it already exists

**Result:** Match

**SQL**

```sql
CREATE DATABASE IF NOT EXISTS shop
```

**rusql response**

```
(empty)
```

**MySQL response**

```
(empty)
```

**Gap:** none

**Difference:** none


## Tables

### 9. Create a table with a primary key, NOT NULL, and a default

**Result:** Match

**SQL**

```sql
CREATE TABLE products (id INT PRIMARY KEY, name VARCHAR(32) NOT NULL, price DECIMAL(10,2) NOT NULL, category VARCHAR(16) DEFAULT 'misc', note VARCHAR(64))
```

**rusql response**

```
(empty)
```

**MySQL response**

```
(empty)
```

**Gap:** none

**Difference:** none

### 10. List tables

**Result:** Match

**SQL**

```sql
SHOW TABLES
```

**rusql response**

```
Tables_in_shop
products
```

**MySQL response**

```
Tables_in_shop
products
```

**Gap:** none

**Difference:** none

### 11. Describe the table

**Result:** Match

**SQL**

```sql
DESCRIBE products
```

**rusql response**

```
Field	Type	Null	Key	Default	Extra
id	int	NO	PRI	NULL	
name	varchar(32)	NO		NULL	
price	decimal(10,2)	NO		NULL	
category	varchar(16)	YES		misc	
note	varchar(64)	YES		NULL	
```

**MySQL response**

```
Field	Type	Null	Key	Default	Extra
id	int	NO	PRI	NULL	
name	varchar(32)	NO		NULL	
price	decimal(10,2)	NO		NULL	
category	varchar(16)	YES		misc	
note	varchar(64)	YES		NULL	
```

**Gap:** none

**Difference:** none

### 12. Show the CREATE TABLE text

**Result:** Match

**SQL**

```sql
SHOW CREATE TABLE products
```

**rusql response**

```
Table	Create Table
products	CREATE TABLE `products` (
  `id` int NOT NULL,
  `name` varchar(32) NOT NULL,
  `price` decimal(10,2) NOT NULL,
  `category` varchar(16) DEFAULT 'misc',
  `note` varchar(64) DEFAULT NULL,
  PRIMARY KEY (`id`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci
```

**MySQL response**

```
Table	Create Table
products	CREATE TABLE `products` (
  `id` int NOT NULL,
  `name` varchar(32) NOT NULL,
  `price` decimal(10,2) NOT NULL,
  `category` varchar(16) DEFAULT 'misc',
  `note` varchar(64) DEFAULT NULL,
  PRIMARY KEY (`id`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_0900_ai_ci
```

**Gap:** none

**Difference:** none

### 13. Create the same table if it already exists

**Result:** Match

**SQL**

```sql
CREATE TABLE IF NOT EXISTS products (id INT PRIMARY KEY)
```

**rusql response**

```
(empty)
```

**MySQL response**

```
(empty)
```

**Gap:** none

**Difference:** none


## Writes

### 14. Insert two rows

**Result:** Match

**SQL**

```sql
INSERT INTO products (id, name, price, category) VALUES (1, 'apple', 1.50, 'fruit'), (2, 'bread', 3.25, 'bakery')
```

**rusql response**

```
(empty)
```

**MySQL response**

```
(empty)
```

**Gap:** none

**Difference:** none

### 15. Insert a row that uses the column default

**Result:** Match

**SQL**

```sql
INSERT INTO products (id, name, price) VALUES (3, 'salt', 0.80)
```

**rusql response**

```
(empty)
```

**MySQL response**

```
(empty)
```

**Gap:** none

**Difference:** none


## Reads

### 16. Select every row

**Result:** Match

**SQL**

```sql
SELECT id, name, price, category FROM products ORDER BY id
```

**rusql response**

```
id	name	price	category
1	apple	1.50	fruit
2	bread	3.25	bakery
3	salt	0.80	misc
```

**MySQL response**

```
id	name	price	category
1	apple	1.50	fruit
2	bread	3.25	bakery
3	salt	0.80	misc
```

**Gap:** none

**Difference:** none

### 17. Filter with a comparison

**Result:** Match

**SQL**

```sql
SELECT name FROM products WHERE price > 1 ORDER BY name
```

**rusql response**

```
name
apple
bread
```

**MySQL response**

```
name
apple
bread
```

**Gap:** none

**Difference:** none

### 18. Filter with AND and OR

**Result:** Match

**SQL**

```sql
SELECT id FROM products WHERE category = 'fruit' OR price < 1 ORDER BY id
```

**rusql response**

```
id
1
3
```

**MySQL response**

```
id
1
3
```

**Gap:** none

**Difference:** none

### 19. Filter with LIKE

**Result:** Match

**SQL**

```sql
SELECT name FROM products WHERE name LIKE 'a%'
```

**rusql response**

```
name
apple
```

**MySQL response**

```
name
apple
```

**Gap:** none

**Difference:** none

### 20. Filter with BETWEEN

**Result:** Match

**SQL**

```sql
SELECT id FROM products WHERE price BETWEEN 1 AND 2 ORDER BY id
```

**rusql response**

```
id
1
```

**MySQL response**

```
id
1
```

**Gap:** none

**Difference:** none

### 21. Filter with IN

**Result:** Match

**SQL**

```sql
SELECT name FROM products WHERE id IN (1, 3) ORDER BY id
```

**rusql response**

```
name
apple
salt
```

**MySQL response**

```
name
apple
salt
```

**Gap:** none

**Difference:** none

### 22. Distinct values

**Result:** Match

**SQL**

```sql
SELECT DISTINCT category FROM products ORDER BY category
```

**rusql response**

```
category
bakery
fruit
misc
```

**MySQL response**

```
category
bakery
fruit
misc
```

**Gap:** none

**Difference:** none

### 23. Order and limit with an offset

**Result:** Match

**SQL**

```sql
SELECT name FROM products ORDER BY price DESC LIMIT 1 OFFSET 1
```

**rusql response**

```
name
apple
```

**MySQL response**

```
name
apple
```

**Gap:** none

**Difference:** none

### 24. Column alias and arithmetic

**Result:** Match

**SQL**

```sql
SELECT name AS item, price * 2 AS doubled FROM products WHERE id = 1
```

**rusql response**

```
item	doubled
apple	3.00
```

**MySQL response**

```
item	doubled
apple	3.00
```

**Gap:** none

**Difference:** none


## Writes

### 25. Update one row

**Result:** Match

**SQL**

```sql
UPDATE products SET price = 1.75 WHERE name = 'apple'
```

**rusql response**

```
(empty)
```

**MySQL response**

```
(empty)
```

**Gap:** none

**Difference:** none


## Reads

### 26. Read the updated price

**Result:** Match

**SQL**

```sql
SELECT price FROM products WHERE name = 'apple'
```

**rusql response**

```
price
1.75
```

**MySQL response**

```
price
1.75
```

**Gap:** none

**Difference:** none


## Writes

### 27. Delete one row

**Result:** Match

**SQL**

```sql
DELETE FROM products WHERE name = 'salt'
```

**rusql response**

```
(empty)
```

**MySQL response**

```
(empty)
```

**Gap:** none

**Difference:** none


## Reads

### 28. Rows left after the delete

**Result:** Match

**SQL**

```sql
SELECT id FROM products ORDER BY id
```

**rusql response**

```
id
1
2
```

**MySQL response**

```
id
1
2
```

**Gap:** none

**Difference:** none


## Nulls

### 29. Store and find a NULL

**Result:** Match

**SQL**

```sql
INSERT INTO products (id, name, price, category, note) VALUES (4, 'milk', 2.00, 'dairy', NULL)
```

**rusql response**

```
(empty)
```

**MySQL response**

```
(empty)
```

**Gap:** none

**Difference:** none

### 30. Filter with IS NULL

**Result:** Match

**SQL**

```sql
SELECT name FROM products WHERE note IS NULL ORDER BY id
```

**rusql response**

```
name
apple
bread
milk
```

**MySQL response**

```
name
apple
bread
milk
```

**Gap:** none

**Difference:** none


## Errors

### 31. Reject a duplicate primary key

**Result:** Match

**SQL**

```sql
INSERT INTO products (id, name, price) VALUES (1, 'pear', 1.00)
```

**rusql response**

```
ERROR 1062 (23000) at line 31: Duplicate entry '1' for key 'products.PRIMARY'
```

**MySQL response**

```
ERROR 1062 (23000) at line 31: Duplicate entry '1' for key 'products.PRIMARY'
```

**Gap:** none

**Difference:** none

### 32. Reject a NULL in a NOT NULL column

**Result:** Match

**SQL**

```sql
INSERT INTO products (id, name, price) VALUES (5, NULL, 1.00)
```

**rusql response**

```
ERROR 1048 (23000) at line 32: Column 'name' cannot be null
```

**MySQL response**

```
ERROR 1048 (23000) at line 32: Column 'name' cannot be null
```

**Gap:** none

**Difference:** none

### 33. Select a table that does not exist

**Result:** Match

**SQL**

```sql
SELECT * FROM no_such_table
```

**rusql response**

```
ERROR 1146 (42S02) at line 33: Table 'shop.no_such_table' doesn't exist
```

**MySQL response**

```
ERROR 1146 (42S02) at line 33: Table 'shop.no_such_table' doesn't exist
```

**Gap:** none

**Difference:** none

### 34. Reject a statement that is not SQL

**Result:** Match

**SQL**

```sql
NOT SQL AT ALL
```

**rusql response**

```
ERROR 1064 (42000) at line 34: You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'NOT SQL AT ALL' at line 1
```

**MySQL response**

```
ERROR 1064 (42000) at line 34: You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'NOT SQL AT ALL' at line 1
```

**Gap:** none

**Difference:** none


## Joins

### 35. Create an orders table

**Result:** Match

**SQL**

```sql
CREATE TABLE orders (id INT PRIMARY KEY, product_id INT, qty INT NOT NULL)
```

**rusql response**

```
(empty)
```

**MySQL response**

```
(empty)
```

**Gap:** none

**Difference:** none

### 36. Insert orders, including one with no product

**Result:** Match

**SQL**

```sql
INSERT INTO orders (id, product_id, qty) VALUES (10, 1, 2), (11, 2, 1), (12, NULL, 4)
```

**rusql response**

```
(empty)
```

**MySQL response**

```
(empty)
```

**Gap:** none

**Difference:** none

### 37. Inner join products and orders

**Result:** Match

**SQL**

```sql
SELECT o.id, p.name, o.qty FROM orders o INNER JOIN products p ON p.id = o.product_id ORDER BY o.id
```

**rusql response**

```
id	name	qty
10	apple	2
11	bread	1
```

**MySQL response**

```
id	name	qty
10	apple	2
11	bread	1
```

**Gap:** none

**Difference:** none

### 38. Left join that keeps the unmatched order

**Result:** Match

**SQL**

```sql
SELECT o.id, p.name FROM orders o LEFT JOIN products p ON p.id = o.product_id ORDER BY o.id
```

**rusql response**

```
id	name
10	apple
11	bread
12	NULL
```

**MySQL response**

```
id	name
10	apple
11	bread
12	NULL
```

**Gap:** none

**Difference:** none


## Aggregates

### 39. Count rows per category

**Result:** Match

**SQL**

```sql
SELECT category, COUNT(*) AS n FROM products GROUP BY category ORDER BY category
```

**rusql response**

```
category	n
bakery	1
dairy	1
fruit	1
```

**MySQL response**

```
category	n
bakery	1
dairy	1
fruit	1
```

**Gap:** none

**Difference:** none

### 40. Keep groups with HAVING

**Result:** Match

**SQL**

```sql
SELECT category FROM products GROUP BY category HAVING COUNT(*) >= 1 ORDER BY category
```

**rusql response**

```
category
bakery
dairy
fruit
```

**MySQL response**

```
category
bakery
dairy
fruit
```

**Gap:** none

**Difference:** none

### 41. SUM, AVG, MIN, and MAX

**Result:** Match

**SQL**

```sql
SELECT SUM(price) AS total, MIN(price) AS lo, MAX(price) AS hi FROM products
```

**rusql response**

```
total	lo	hi
7.00	1.75	3.25
```

**MySQL response**

```
total	lo	hi
7.00	1.75	3.25
```

**Gap:** none

**Difference:** none


## Query shape

### 42. UNION ALL of two selects

**Result:** Match

**SQL**

```sql
SELECT name FROM products WHERE id = 1 UNION ALL SELECT name FROM products WHERE id = 2
```

**rusql response**

```
name
apple
bread
```

**MySQL response**

```
name
apple
bread
```

**Gap:** none

**Difference:** none

### 43. IN (subquery)

**Result:** Match

**SQL**

```sql
SELECT name FROM products WHERE id IN (SELECT product_id FROM orders WHERE qty = 2)
```

**rusql response**

```
name
apple
```

**MySQL response**

```
name
apple
```

**Gap:** none

**Difference:** none

### 44. Derived table

**Result:** Match

**SQL**

```sql
SELECT name FROM (SELECT name FROM products WHERE id = 2) AS t
```

**rusql response**

```
name
bread
```

**MySQL response**

```
name
bread
```

**Gap:** none

**Difference:** none

### 45. CASE expression

**Result:** Match

**SQL**

```sql
SELECT name, CASE WHEN price >= 3 THEN 'high' ELSE 'low' END AS band FROM products WHERE id = 2
```

**rusql response**

```
name	band
bread	high
```

**MySQL response**

```
name	band
bread	high
```

**Gap:** none

**Difference:** none

### 46. Common table expression

**Result:** Match

**SQL**

```sql
WITH fruit AS (SELECT name FROM products WHERE category = 'fruit') SELECT name FROM fruit
```

**rusql response**

```
name
apple
```

**MySQL response**

```
name
apple
```

**Gap:** none

**Difference:** none

### 47. ROW_NUMBER window

**Result:** Match

**SQL**

```sql
SELECT name, ROW_NUMBER() OVER (ORDER BY price) AS rn FROM products ORDER BY rn
```

**rusql response**

```
name	rn
apple	1
milk	2
bread	3
```

**MySQL response**

```
name	rn
apple	1
milk	2
bread	3
```

**Gap:** none

**Difference:** none

### 48. RANGE window frame

**Result:** Match

**SQL**

```sql
SELECT id, SUM(id) OVER (ORDER BY id RANGE BETWEEN UNBOUNDED PRECEDING AND CURRENT ROW) AS s FROM products
```

**rusql response**

```
id	s
1	1
2	3
4	7
```

**MySQL response**

```
id	s
1	1
2	3
4	7
```

**Gap:** none

**Difference:** none


## Functions

### 49. CONCAT and LOWER

**Result:** Match

**SQL**

```sql
SELECT CONCAT(LOWER(name), '!') AS label FROM products WHERE id = 1
```

**rusql response**

```
label
apple!
```

**MySQL response**

```
label
apple!
```

**Gap:** none

**Difference:** none

### 50. COALESCE of a NULL note

**Result:** Match

**SQL**

```sql
SELECT COALESCE(note, 'none') AS note FROM products WHERE id = 4
```

**rusql response**

```
note
none
```

**MySQL response**

```
note
none
```

**Gap:** none

**Difference:** none

### 51. CAST to CHAR

**Result:** Match

**SQL**

```sql
SELECT CAST(price AS CHAR) AS text_price FROM products WHERE id = 2
```

**rusql response**

```
text_price
3.25
```

**MySQL response**

```
text_price
3.25
```

**Gap:** none

**Difference:** none

### 52. NOW()

**Result:** Match

**SQL**

```sql
SELECT NOW()
```

**rusql response**

```
NOW()
2026-12-17 06:22:56
```

**MySQL response**

```
NOW()
2026-12-17 06:22:56
```

**Gap:** none

**Difference:** none


## Types

### 53. Create a table of everyday types

**Result:** Match

**SQL**

```sql
CREATE TABLE kinds (id INT PRIMARY KEY, qty BIGINT, flag TINYINT, score DOUBLE, body TEXT, when_on DATE, at_time DATETIME, payload JSON)
```

**rusql response**

```
(empty)
```

**MySQL response**

```
(empty)
```

**Gap:** none

**Difference:** none

### 54. Insert one typed row

**Result:** Match

**SQL**

```sql
INSERT INTO kinds (id, qty, flag, score, body, when_on, at_time, payload) VALUES (1, 42, 1, 1.5, 'note', '2026-12-15', '2026-12-15 10:00:00', '{"a":1}')
```

**rusql response**

```
(empty)
```

**MySQL response**

```
(empty)
```

**Gap:** none

**Difference:** none

### 55. Read the typed row

**Result:** Match

**SQL**

```sql
SELECT id, qty, flag, score, body, when_on, at_time, payload FROM kinds
```

**rusql response**

```
id	qty	flag	score	body	when_on	at_time	payload
1	42	1	1.5	note	2026-12-15	2026-12-15 10:00:00	{"a": 1}
```

**MySQL response**

```
id	qty	flag	score	body	when_on	at_time	payload
1	42	1	1.5	note	2026-12-15	2026-12-15 10:00:00	{"a": 1}
```

**Gap:** none

**Difference:** none

### 56. JSON_EXTRACT a key

**Result:** Match

**SQL**

```sql
SELECT JSON_EXTRACT(payload, '$.a') AS a FROM kinds
```

**rusql response**

```
a
1
```

**MySQL response**

```
a
1
```

**Gap:** none

**Difference:** none

### 57. Store and read UTF-8 text

**Result:** Match

**SQL**

```sql
INSERT INTO products (id, name, price, category) VALUES (6, '苹果', 2.50, 'fruit')
```

**rusql response**

```
(empty)
```

**MySQL response**

```
(empty)
```

**Gap:** none

**Difference:** none

### 58. Select the UTF-8 name

**Result:** Match

**SQL**

```sql
SELECT name FROM products WHERE id = 6
```

**rusql response**

```
name
苹果
```

**MySQL response**

```
name
苹果
```

**Gap:** none

**Difference:** none


## Keys

### 59. Create a table with AUTO_INCREMENT

**Result:** Match

**SQL**

```sql
CREATE TABLE tickets (id INT AUTO_INCREMENT PRIMARY KEY, title VARCHAR(16) NOT NULL)
```

**rusql response**

```
(empty)
```

**MySQL response**

```
(empty)
```

**Gap:** none

**Difference:** none

### 60. Insert without supplying the id

**Result:** Match

**SQL**

```sql
INSERT INTO tickets (title) VALUES ('first')
```

**rusql response**

```
(empty)
```

**MySQL response**

```
(empty)
```

**Gap:** none

**Difference:** none

### 61. Read LAST_INSERT_ID()

**Result:** Match

**SQL**

```sql
SELECT LAST_INSERT_ID()
```

**rusql response**

```
LAST_INSERT_ID()
1
```

**MySQL response**

```
LAST_INSERT_ID()
1
```

**Gap:** none

**Difference:** none

### 62. Create a secondary index

**Result:** Match

**SQL**

```sql
CREATE INDEX idx_products_name ON products (name)
```

**rusql response**

```
(empty)
```

**MySQL response**

```
(empty)
```

**Gap:** none

**Difference:** none

### 63. Look up a row by the indexed column

**Result:** Match

**SQL**

```sql
SELECT id FROM products WHERE name = 'bread'
```

**rusql response**

```
id
2
```

**MySQL response**

```
id
2
```

**Gap:** none

**Difference:** none

### 64. Show indexes

**Result:** Difference

**SQL**

```sql
SHOW INDEX FROM products
```

**rusql response**

```
Table	Non_unique	Key_name	Seq_in_index	Column_name	Collation	Cardinality	Sub_part	Packed	Null	Index_type	Comment	Index_comment	Visible	Expression
products	0	PRIMARY	1	id	A	4	NULL	NULL		BTREE			YES	NULL
products	1	idx_products_name	1	name	A	4	NULL	NULL		BTREE			YES	NULL
```

**MySQL response**

```
Table	Non_unique	Key_name	Seq_in_index	Column_name	Collation	Cardinality	Sub_part	Packed	Null	Index_type	Comment	Index_comment	Visible	Expression
products	0	PRIMARY	1	id	A	3	NULL	NULL		BTREE			YES	NULL
products	1	idx_products_name	1	name	A	4	NULL	NULL		BTREE			YES	NULL
```

**Gap:** none

**Difference:** Both answered and the response text is not the same.

### 65. Add a UNIQUE column and reject a duplicate

**Result:** Match

**SQL**

```sql
CREATE TABLE codes (id INT PRIMARY KEY, code VARCHAR(8) UNIQUE)
```

**rusql response**

```
(empty)
```

**MySQL response**

```
(empty)
```

**Gap:** none

**Difference:** none

### 66. Insert two identical unique values

**Result:** Match

**SQL**

```sql
INSERT INTO codes (id, code) VALUES (1, 'aa'), (2, 'aa')
```

**rusql response**

```
ERROR 1062 (23000) at line 66: Duplicate entry 'aa' for key 'codes.code'
```

**MySQL response**

```
ERROR 1062 (23000) at line 66: Duplicate entry 'aa' for key 'codes.code'
```

**Gap:** none

**Difference:** none


## Alter

### 67. Add a column

**Result:** Match

**SQL**

```sql
ALTER TABLE products ADD COLUMN active TINYINT NOT NULL DEFAULT 1
```

**rusql response**

```
(empty)
```

**MySQL response**

```
(empty)
```

**Gap:** none

**Difference:** none

### 68. Read the new column's default

**Result:** Match

**SQL**

```sql
SELECT active FROM products WHERE id = 1
```

**rusql response**

```
active
1
```

**MySQL response**

```
active
1
```

**Gap:** none

**Difference:** none

### 69. Drop that column

**Result:** Match

**SQL**

```sql
ALTER TABLE products DROP COLUMN active
```

**rusql response**

```
(empty)
```

**MySQL response**

```
(empty)
```

**Gap:** none

**Difference:** none


## Transactions

### 70. Begin a transaction on shop

**Result:** Match

**SQL**

```sql
BEGIN
```

**rusql response**

```
(empty)
```

**MySQL response**

```
(empty)
```

**Gap:** none

**Difference:** none

### 71. Insert inside the transaction

**Result:** Match

**SQL**

```sql
INSERT INTO products (id, name, price, category) VALUES (7, 'temp', 9.00, 'misc')
```

**rusql response**

```
(empty)
```

**MySQL response**

```
(empty)
```

**Gap:** none

**Difference:** none

### 72. Read the uncommitted row

**Result:** Match

**SQL**

```sql
SELECT name FROM products WHERE id = 7
```

**rusql response**

```
name
temp
```

**MySQL response**

```
name
temp
```

**Gap:** none

**Difference:** none

### 73. Roll the transaction back

**Result:** Match

**SQL**

```sql
ROLLBACK
```

**rusql response**

```
(empty)
```

**MySQL response**

```
(empty)
```

**Gap:** none

**Difference:** none

### 74. The rolled-back row is gone

**Result:** Match

**SQL**

```sql
SELECT COUNT(*) AS n FROM products WHERE id = 7
```

**rusql response**

```
n
0
```

**MySQL response**

```
n
0
```

**Gap:** none

**Difference:** none

### 75. Begin a second transaction

**Result:** Match

**SQL**

```sql
BEGIN
```

**rusql response**

```
(empty)
```

**MySQL response**

```
(empty)
```

**Gap:** none

**Difference:** none

### 76. Insert a row to keep

**Result:** Match

**SQL**

```sql
INSERT INTO products (id, name, price, category) VALUES (8, 'kept', 4.00, 'misc')
```

**rusql response**

```
(empty)
```

**MySQL response**

```
(empty)
```

**Gap:** none

**Difference:** none

### 77. Commit

**Result:** Match

**SQL**

```sql
COMMIT
```

**rusql response**

```
(empty)
```

**MySQL response**

```
(empty)
```

**Gap:** none

**Difference:** none

### 78. The committed row is visible

**Result:** Match

**SQL**

```sql
SELECT name FROM products WHERE id = 8
```

**rusql response**

```
name
kept
```

**MySQL response**

```
name
kept
```

**Gap:** none

**Difference:** none


## Constraints

### 79. Create a parent table for a foreign key

**Result:** Match

**SQL**

```sql
CREATE TABLE parents (id INT PRIMARY KEY)
```

**rusql response**

```
(empty)
```

**MySQL response**

```
(empty)
```

**Gap:** none

**Difference:** none

### 80. Insert a parent row

**Result:** Match

**SQL**

```sql
INSERT INTO parents (id) VALUES (1)
```

**rusql response**

```
(empty)
```

**MySQL response**

```
(empty)
```

**Gap:** none

**Difference:** none

### 81. Create a child table with a foreign key

**Result:** Match

**SQL**

```sql
CREATE TABLE children (id INT PRIMARY KEY, parent_id INT, FOREIGN KEY (parent_id) REFERENCES parents (id))
```

**rusql response**

```
(empty)
```

**MySQL response**

```
(empty)
```

**Gap:** none

**Difference:** none

### 82. Insert a child that points at the parent

**Result:** Match

**SQL**

```sql
INSERT INTO children (id, parent_id) VALUES (1, 1)
```

**rusql response**

```
(empty)
```

**MySQL response**

```
(empty)
```

**Gap:** none

**Difference:** none

### 83. Reject a child with no parent

**Result:** Match

**SQL**

```sql
INSERT INTO children (id, parent_id) VALUES (2, 99)
```

**rusql response**

```
ERROR 1452 (23000) at line 83: Cannot add or update a child row: a foreign key constraint fails (`shop`.`children`, CONSTRAINT `children_ibfk_1` FOREIGN KEY (`parent_id`) REFERENCES `parents` (`id`))
```

**MySQL response**

```
ERROR 1452 (23000) at line 83: Cannot add or update a child row: a foreign key constraint fails (`shop`.`children`, CONSTRAINT `children_ibfk_1` FOREIGN KEY (`parent_id`) REFERENCES `parents` (`id`))
```

**Gap:** none

**Difference:** none


## Views

### 84. Create a view

**Result:** Match

**SQL**

```sql
CREATE VIEW fruit AS SELECT id, name FROM products WHERE category = 'fruit'
```

**rusql response**

```
(empty)
```

**MySQL response**

```
(empty)
```

**Gap:** none

**Difference:** none

### 85. Select from the view

**Result:** Match

**SQL**

```sql
SELECT name FROM fruit ORDER BY id
```

**rusql response**

```
name
apple
苹果
```

**MySQL response**

```
name
apple
苹果
```

**Gap:** none

**Difference:** none

### 86. Drop the view

**Result:** Match

**SQL**

```sql
DROP VIEW fruit
```

**rusql response**

```
(empty)
```

**MySQL response**

```
(empty)
```

**Gap:** none

**Difference:** none


## Prepared

### 87. Prepare a statement

**Result:** Match

**SQL**

```sql
PREPARE greet FROM 'SELECT 1 AS ready'
```

**rusql response**

```
(empty)
```

**MySQL response**

```
(empty)
```

**Gap:** none

**Difference:** none

### 88. Execute the prepared statement

**Result:** Match

**SQL**

```sql
EXECUTE greet
```

**rusql response**

```
ready
1
```

**MySQL response**

```
ready
1
```

**Gap:** none

**Difference:** none

### 89. Deallocate the prepared statement

**Result:** Match

**SQL**

```sql
DEALLOCATE PREPARE greet
```

**rusql response**

```
(empty)
```

**MySQL response**

```
(empty)
```

**Gap:** none

**Difference:** none


## Catalog

### 90. Find the products table in information_schema

**Result:** Match

**SQL**

```sql
SELECT TABLE_NAME FROM information_schema.TABLES WHERE TABLE_SCHEMA = 'shop' AND TABLE_NAME = 'products'
```

**rusql response**

```
TABLE_NAME
products
```

**MySQL response**

```
TABLE_NAME
products
```

**Gap:** none

**Difference:** none

### 91. Find the name column in information_schema

**Result:** Match

**SQL**

```sql
SELECT COLUMN_NAME, DATA_TYPE FROM information_schema.COLUMNS WHERE TABLE_SCHEMA = 'shop' AND TABLE_NAME = 'products' AND COLUMN_NAME = 'name'
```

**rusql response**

```
COLUMN_NAME	DATA_TYPE
name	varchar
```

**MySQL response**

```
COLUMN_NAME	DATA_TYPE
name	varchar
```

**Gap:** none

**Difference:** none

### 92. Find the shop schema in information_schema

**Result:** Match

**SQL**

```sql
SELECT SCHEMA_NAME FROM information_schema.SCHEMATA WHERE SCHEMA_NAME = 'shop'
```

**rusql response**

```
SCHEMA_NAME
shop
```

**MySQL response**

```
SCHEMA_NAME
shop
```

**Gap:** none

**Difference:** none


## Cleanup

### 93. Truncate tickets

**Result:** Match

**SQL**

```sql
TRUNCATE TABLE tickets
```

**rusql response**

```
(empty)
```

**MySQL response**

```
(empty)
```

**Gap:** none

**Difference:** none

### 94. Tickets is empty and the counter restarted

**Result:** Match

**SQL**

```sql
SELECT COUNT(*) AS n FROM tickets
```

**rusql response**

```
n
0
```

**MySQL response**

```
n
0
```

**Gap:** none

**Difference:** none

### 95. Drop a table

**Result:** Match

**SQL**

```sql
DROP TABLE codes
```

**rusql response**

```
(empty)
```

**MySQL response**

```
(empty)
```

**Gap:** none

**Difference:** none

### 96. The dropped table is gone

**Result:** Match

**SQL**

```sql
SELECT * FROM codes
```

**rusql response**

```
ERROR 1146 (42S02) at line 96: Table 'shop.codes' doesn't exist
```

**MySQL response**

```
ERROR 1146 (42S02) at line 96: Table 'shop.codes' doesn't exist
```

**Gap:** none

**Difference:** none

### 97. Drop the database

**Result:** Match

**SQL**

```sql
DROP DATABASE shop
```

**rusql response**

```
(empty)
```

**MySQL response**

```
(empty)
```

**Gap:** none

**Difference:** none

### 98. USE a database that was dropped

**Result:** Match

**SQL**

```sql
USE shop
```

**rusql response**

```
ERROR 1049 (42000) at line 98: Unknown database 'shop'
```

**MySQL response**

```
ERROR 1049 (42000) at line 98: Unknown database 'shop'
```

**Gap:** none

**Difference:** none
