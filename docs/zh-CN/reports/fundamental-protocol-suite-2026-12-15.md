# 基础 MySQL 协议清单 — 2026-12-15

**读者：** 用官方 `mysql` 客户端发送普通 SQL，把 rusql 和 MySQL 放在一起看的人。

**English:** [fundamental-protocol-suite-2026-12-15.md](../../en/reports/fundamental-protocol-suite-2026-12-15.md)

这份清单独立于 rusql 的 `mysql-diff` 夹具。每台服务器一条会话：每条语句都在前面那些语句的同一条连接上执行，这是人和迁移脚本使用 MySQL 的方式。下面每个用例都给出两边的响应。

**范围：** 98 条语句，覆盖会话身份、数据库、表、常用类型、插入和更新、过滤、连接、聚合、CTE、一个窗口、函数、键、事务、外键、视图、准备语句、`information_schema` 和清理。这份清单不含：复制、GIS、全文、角色、TLS、存储过程和插件。

**连接中断：** 插入 UTF-8 名称 `苹果` 时，rusql 在 `crates/rusql-server/src/audit.rs` panic（字节下标落在字符「果」内部）。官方客户端报 errno 2013。运行器用同一数据目录重新启动 rusql，并在下一条语句之前在新连接上发送 `USE shop`。MySQL 的连接没有中断，所以 MySQL 的错误行号继续累加，rusql 的行号从新连接重新计数。

**环境：** 2026-12-15 10:57 北京时间。rusql `rusql-server 0.1.0`，端口 3325，默认 WAL 同步。MySQL `8.0.46`。客户端 `mysql  Ver 8.0.46-0ubuntu0.24.04.6 for Linux on x86_64 ((Ubuntu))`。git `c2d388a`。

## 汇总

| 结果 | 用例数 | 含义 |
|------|------:|------|
| 一致 | 58 | 同样成功或同样拒绝，且响应文本相同 |
| 差异 | 12 | 两边都有响应，或都拒绝，但文本或 errno 不同 |
| 缺口 | 28 | MySQL 完成了这项基础行为，rusql 没有（报错、缺行或缺列） |

`SHOW DATABASES` 不会和 MySQL 逐行相同：两边内置库不一样。这些用例仍列在下面，方便看到原文。


## Session

### 1. 服务器版本

**结果:** 差异

**SQL**

```sql
SELECT VERSION()
```

**rusql 响应**

```
VERSION()
8.0.33-rusql
```

**MySQL 响应**

```
VERSION()
8.0.46
```

**缺口:** 无

**差异:** 两边都有响应，文本不同。

### 2. 当前库、用户和连接号

**结果:** 差异

**SQL**

```sql
SELECT DATABASE(), USER(), CONNECTION_ID()
```

**rusql 响应**

```
DATABASE()	USER()	CONNECTION_ID()
rusql	root@%	3
```

**MySQL 响应**

```
DATABASE()	USER()	CONNECTION_ID()
NULL	root@172.17.0.1	11
```

**缺口:** 无

**差异:** 两边都有响应，文本不同。

### 3. 数字、字符串和 NULL 字面量

**结果:** 一致

**SQL**

```sql
SELECT 1 AS n, 'hello' AS s, NULL AS z
```

**rusql 响应**

```
n	s	z
1	hello	NULL
```

**MySQL 响应**

```
n	s	z
1	hello	NULL
```

**缺口:** 无

**差异:** 无


## Databases

### 4. 创建数据库

**结果:** 一致

**SQL**

```sql
CREATE DATABASE shop
```

**rusql 响应**

```
(empty)
```

**MySQL 响应**

```
(empty)
```

**缺口:** 无

**差异:** 无

### 5. 切换到该数据库

**结果:** 一致

**SQL**

```sql
USE shop
```

**rusql 响应**

```
(empty)
```

**MySQL 响应**

```
(empty)
```

**缺口:** 无

**差异:** 无

### 6. USE 之后的当前库

**结果:** 一致

**SQL**

```sql
SELECT DATABASE()
```

**rusql 响应**

```
DATABASE()
shop
```

**MySQL 响应**

```
DATABASE()
shop
```

**缺口:** 无

**差异:** 无

### 7. 列出数据库

**结果:** 差异

**SQL**

```sql
SHOW DATABASES
```

**rusql 响应**

```
Database
rusql
shop
```

**MySQL 响应**

```
Database
information_schema
mysql
performance_schema
shop
sys
```

**缺口:** 无

**差异:** 两边都有响应，文本不同。

### 8. 库已存在时的 IF NOT EXISTS

**结果:** 一致

**SQL**

```sql
CREATE DATABASE IF NOT EXISTS shop
```

**rusql 响应**

```
(empty)
```

**MySQL 响应**

```
(empty)
```

**缺口:** 无

**差异:** 无


## Tables

### 9. 建表：主键、非空和默认值

**结果:** 一致

**SQL**

```sql
CREATE TABLE products (id INT PRIMARY KEY, name VARCHAR(32) NOT NULL, price DECIMAL(10,2) NOT NULL, category VARCHAR(16) DEFAULT 'misc', note VARCHAR(64))
```

**rusql 响应**

```
(empty)
```

**MySQL 响应**

```
(empty)
```

**缺口:** 无

**差异:** 无

### 10. 列出表

**结果:** 一致

**SQL**

```sql
SHOW TABLES
```

**rusql 响应**

```
Tables_in_shop
products
```

**MySQL 响应**

```
Tables_in_shop
products
```

**缺口:** 无

**差异:** 无

### 11. 查看表结构

**结果:** 差异

**SQL**

```sql
DESCRIBE products
```

**rusql 响应**

```
Field	Type	Null	Key	Default	Extra
id	int	NO	PRI	NULL	NULL
name	varchar(32)	NO	NULL	NULL	NULL
price	decimal(10,2)	NO	NULL	NULL	NULL
category	varchar(16)	YES	NULL	'misc'	NULL
note	varchar(64)	YES	NULL	NULL	NULL
```

**MySQL 响应**

```
Field	Type	Null	Key	Default	Extra
id	int	NO	PRI	NULL	
name	varchar(32)	NO		NULL	
price	decimal(10,2)	NO		NULL	
category	varchar(16)	YES		misc	
note	varchar(64)	YES		NULL	
```

**缺口:** 无

**差异:** 两边都有响应，文本不同。

### 12. 查看建表语句

**结果:** 差异

**SQL**

```sql
SHOW CREATE TABLE products
```

**rusql 响应**

```
Table	Create Table
products	CREATE TABLE `products` (`id` INT NOT NULL PRIMARY KEY, `name` VARCHAR(32) NOT NULL, `price` DECIMAL(10,2) NOT NULL, `category` VARCHAR(16) DEFAULT 'misc', `note` VARCHAR(64))
```

**MySQL 响应**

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

**缺口:** 无

**差异:** 两边都有响应，文本不同。

### 13. 表已存在时的 IF NOT EXISTS

**结果:** 缺口

**SQL**

```sql
CREATE TABLE IF NOT EXISTS products (id INT PRIMARY KEY)
```

**rusql 响应**

```
ERROR 1146 (HY000) at line 13: table 'products' already exists
```

**MySQL 响应**

```
(empty)
```

**缺口:** rusql 返回 errno 1146；MySQL 成功。

**差异:** MySQL 接受了这条语句，rusql 没有。


## Writes

### 14. 插入两行

**结果:** 一致

**SQL**

```sql
INSERT INTO products (id, name, price, category) VALUES (1, 'apple', 1.50, 'fruit'), (2, 'bread', 3.25, 'bakery')
```

**rusql 响应**

```
(empty)
```

**MySQL 响应**

```
(empty)
```

**缺口:** 无

**差异:** 无

### 15. 插入时使用列默认值

**结果:** 一致

**SQL**

```sql
INSERT INTO products (id, name, price) VALUES (3, 'salt', 0.80)
```

**rusql 响应**

```
(empty)
```

**MySQL 响应**

```
(empty)
```

**缺口:** 无

**差异:** 无


## Reads

### 16. 查询全部行

**结果:** 一致

**SQL**

```sql
SELECT id, name, price, category FROM products ORDER BY id
```

**rusql 响应**

```
id	name	price	category
1	apple	1.50	fruit
2	bread	3.25	bakery
3	salt	0.80	misc
```

**MySQL 响应**

```
id	name	price	category
1	apple	1.50	fruit
2	bread	3.25	bakery
3	salt	0.80	misc
```

**缺口:** 无

**差异:** 无

### 17. 比较条件过滤

**结果:** 一致

**SQL**

```sql
SELECT name FROM products WHERE price > 1 ORDER BY name
```

**rusql 响应**

```
name
apple
bread
```

**MySQL 响应**

```
name
apple
bread
```

**缺口:** 无

**差异:** 无

### 18. AND 与 OR 过滤

**结果:** 一致

**SQL**

```sql
SELECT id FROM products WHERE category = 'fruit' OR price < 1 ORDER BY id
```

**rusql 响应**

```
id
1
3
```

**MySQL 响应**

```
id
1
3
```

**缺口:** 无

**差异:** 无

### 19. LIKE 过滤

**结果:** 一致

**SQL**

```sql
SELECT name FROM products WHERE name LIKE 'a%'
```

**rusql 响应**

```
name
apple
```

**MySQL 响应**

```
name
apple
```

**缺口:** 无

**差异:** 无

### 20. BETWEEN 过滤

**结果:** 一致

**SQL**

```sql
SELECT id FROM products WHERE price BETWEEN 1 AND 2 ORDER BY id
```

**rusql 响应**

```
id
1
```

**MySQL 响应**

```
id
1
```

**缺口:** 无

**差异:** 无

### 21. IN 过滤

**结果:** 缺口

**SQL**

```sql
SELECT name FROM products WHERE id IN (1, 3) ORDER BY id
```

**rusql 响应**

```
ERROR 1105 (HY000) at line 21: unknown ORDER BY column 'id'
```

**MySQL 响应**

```
name
apple
salt
```

**缺口:** rusql 返回 errno 1105；MySQL 成功。

**差异:** MySQL 接受了这条语句，rusql 没有。

### 22. 去重

**结果:** 一致

**SQL**

```sql
SELECT DISTINCT category FROM products ORDER BY category
```

**rusql 响应**

```
category
bakery
fruit
misc
```

**MySQL 响应**

```
category
bakery
fruit
misc
```

**缺口:** 无

**差异:** 无

### 23. 排序、LIMIT 和 OFFSET

**结果:** 缺口

**SQL**

```sql
SELECT name FROM products ORDER BY price DESC LIMIT 1 OFFSET 1
```

**rusql 响应**

```
ERROR 1105 (HY000) at line 23: unknown ORDER BY column 'price'
```

**MySQL 响应**

```
name
apple
```

**缺口:** rusql 返回 errno 1105；MySQL 成功。

**差异:** MySQL 接受了这条语句，rusql 没有。

### 24. 列别名和算术

**结果:** 缺口

**SQL**

```sql
SELECT name AS item, price * 2 AS doubled FROM products WHERE id = 1
```

**rusql 响应**

```
ERROR 1105 (HY000) at line 24: arithmetic on non-numeric
```

**MySQL 响应**

```
item	doubled
apple	3.00
```

**缺口:** rusql 返回 errno 1105；MySQL 成功。

**差异:** MySQL 接受了这条语句，rusql 没有。


## Writes

### 25. 更新一行

**结果:** 一致

**SQL**

```sql
UPDATE products SET price = 1.75 WHERE name = 'apple'
```

**rusql 响应**

```
(empty)
```

**MySQL 响应**

```
(empty)
```

**缺口:** 无

**差异:** 无


## Reads

### 26. 读出更新后的价格

**结果:** 一致

**SQL**

```sql
SELECT price FROM products WHERE name = 'apple'
```

**rusql 响应**

```
price
1.75
```

**MySQL 响应**

```
price
1.75
```

**缺口:** 无

**差异:** 无


## Writes

### 27. 删除一行

**结果:** 一致

**SQL**

```sql
DELETE FROM products WHERE name = 'salt'
```

**rusql 响应**

```
(empty)
```

**MySQL 响应**

```
(empty)
```

**缺口:** 无

**差异:** 无


## Reads

### 28. 删除后剩余的行

**结果:** 一致

**SQL**

```sql
SELECT id FROM products ORDER BY id
```

**rusql 响应**

```
id
1
2
```

**MySQL 响应**

```
id
1
2
```

**缺口:** 无

**差异:** 无


## Nulls

### 29. 写入并查找 NULL

**结果:** 一致

**SQL**

```sql
INSERT INTO products (id, name, price, category, note) VALUES (4, 'milk', 2.00, 'dairy', NULL)
```

**rusql 响应**

```
(empty)
```

**MySQL 响应**

```
(empty)
```

**缺口:** 无

**差异:** 无

### 30. IS NULL 过滤

**结果:** 缺口

**SQL**

```sql
SELECT name FROM products WHERE note IS NULL ORDER BY id
```

**rusql 响应**

```
ERROR 1105 (HY000) at line 30: unknown ORDER BY column 'id'
```

**MySQL 响应**

```
name
apple
bread
milk
```

**缺口:** rusql 返回 errno 1105；MySQL 成功。

**差异:** MySQL 接受了这条语句，rusql 没有。


## Errors

### 31. 拒绝重复主键

**结果:** 差异

**SQL**

```sql
INSERT INTO products (id, name, price) VALUES (1, 'pear', 1.00)
```

**rusql 响应**

```
ERROR 1062 (HY000) at line 31: Duplicate entry '1' for key 'PRIMARY'
```

**MySQL 响应**

```
ERROR 1062 (23000) at line 31: Duplicate entry '1' for key 'products.PRIMARY'
```

**缺口:** 无

**差异:** 两边都拒绝了这条语句，errno 相同，文本不同。

### 32. 拒绝向非空列写入 NULL

**结果:** 缺口

**SQL**

```sql
INSERT INTO products (id, name, price) VALUES (5, NULL, 1.00)
```

**rusql 响应**

```
(empty)
```

**MySQL 响应**

```
ERROR 1048 (23000) at line 32: Column 'name' cannot be null
```

**缺口:** rusql 接受了这条语句；MySQL 返回 errno 1048.

**差异:** MySQL 拒绝了 rusql 执行成功的语句。

### 33. 查询不存在的表

**结果:** 差异

**SQL**

```sql
SELECT * FROM no_such_table
```

**rusql 响应**

```
ERROR 1146 (HY000) at line 33: Table 'shop.no_such_table' doesn't exist
```

**MySQL 响应**

```
ERROR 1146 (42S02) at line 33: Table 'shop.no_such_table' doesn't exist
```

**缺口:** 无

**差异:** 两边都拒绝了这条语句，errno 相同，文本不同。

### 34. 拒绝非法语句

**结果:** 差异

**SQL**

```sql
NOT SQL AT ALL
```

**rusql 响应**

```
ERROR 1064 (HY000) at line 34: SQL parse error: sql parser error: Expected: an SQL statement, found: NOT at Line: 1, Column: 1
```

**MySQL 响应**

```
ERROR 1064 (42000) at line 34: You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'NOT SQL AT ALL' at line 1
```

**缺口:** 无

**差异:** 两边都拒绝了这条语句，errno 相同，文本不同。


## Joins

### 35. 创建订单表

**结果:** 一致

**SQL**

```sql
CREATE TABLE orders (id INT PRIMARY KEY, product_id INT, qty INT NOT NULL)
```

**rusql 响应**

```
(empty)
```

**MySQL 响应**

```
(empty)
```

**缺口:** 无

**差异:** 无

### 36. 插入订单，含一条没有商品的

**结果:** 一致

**SQL**

```sql
INSERT INTO orders (id, product_id, qty) VALUES (10, 1, 2), (11, 2, 1), (12, NULL, 4)
```

**rusql 响应**

```
(empty)
```

**MySQL 响应**

```
(empty)
```

**缺口:** 无

**差异:** 无

### 37. 内连接商品和订单

**结果:** 一致

**SQL**

```sql
SELECT o.id, p.name, o.qty FROM orders o INNER JOIN products p ON p.id = o.product_id ORDER BY o.id
```

**rusql 响应**

```
id	name	qty
10	apple	2
11	bread	1
```

**MySQL 响应**

```
id	name	qty
10	apple	2
11	bread	1
```

**缺口:** 无

**差异:** 无

### 38. 左连接保留未匹配的订单

**结果:** 一致

**SQL**

```sql
SELECT o.id, p.name FROM orders o LEFT JOIN products p ON p.id = o.product_id ORDER BY o.id
```

**rusql 响应**

```
id	name
10	apple
11	bread
12	NULL
```

**MySQL 响应**

```
id	name
10	apple
11	bread
12	NULL
```

**缺口:** 无

**差异:** 无


## Aggregates

### 39. 按类别计数

**结果:** 缺口

**SQL**

```sql
SELECT category, COUNT(*) AS n FROM products GROUP BY category ORDER BY category
```

**rusql 响应**

```
category	n
bakery	1
dairy	1
fruit	1
misc	1
```

**MySQL 响应**

```
category	n
bakery	1
dairy	1
fruit	1
```

**缺口:** 两边都成功，结果行不同。

**差异:** 单元格文本不同。

### 40. 用 HAVING 过滤分组

**结果:** 缺口

**SQL**

```sql
SELECT category FROM products GROUP BY category HAVING COUNT(*) >= 1 ORDER BY category
```

**rusql 响应**

```
ERROR 1105 (HY000) at line 40: unknown HAVING aggregate 'COUNT(*)'
```

**MySQL 响应**

```
category
bakery
dairy
fruit
```

**缺口:** rusql 返回 errno 1105；MySQL 成功。

**差异:** MySQL 接受了这条语句，rusql 没有。

### 41. SUM、AVG、MIN、MAX

**结果:** 缺口

**SQL**

```sql
SELECT SUM(price) AS total, MIN(price) AS lo, MAX(price) AS hi FROM products
```

**rusql 响应**

```
ERROR 1105 (HY000) at line 41: unsupported function: SUM
```

**MySQL 响应**

```
total	lo	hi
7.00	1.75	3.25
```

**缺口:** rusql 返回 errno 1105；MySQL 成功。

**差异:** MySQL 接受了这条语句，rusql 没有。


## Query shape

### 42. 两个查询的 UNION ALL

**结果:** 一致

**SQL**

```sql
SELECT name FROM products WHERE id = 1 UNION ALL SELECT name FROM products WHERE id = 2
```

**rusql 响应**

```
name
apple
bread
```

**MySQL 响应**

```
name
apple
bread
```

**缺口:** 无

**差异:** 无

### 43. IN 子查询

**结果:** 一致

**SQL**

```sql
SELECT name FROM products WHERE id IN (SELECT product_id FROM orders WHERE qty = 2)
```

**rusql 响应**

```
name
apple
```

**MySQL 响应**

```
name
apple
```

**缺口:** 无

**差异:** 无

### 44. 派生表

**结果:** 一致

**SQL**

```sql
SELECT name FROM (SELECT name FROM products WHERE id = 2) AS t
```

**rusql 响应**

```
name
bread
```

**MySQL 响应**

```
name
bread
```

**缺口:** 无

**差异:** 无

### 45. CASE 表达式

**结果:** 一致

**SQL**

```sql
SELECT name, CASE WHEN price >= 3 THEN 'high' ELSE 'low' END AS band FROM products WHERE id = 2
```

**rusql 响应**

```
name	band
bread	high
```

**MySQL 响应**

```
name	band
bread	high
```

**缺口:** 无

**差异:** 无

### 46. 公用表表达式

**结果:** 一致

**SQL**

```sql
WITH fruit AS (SELECT name FROM products WHERE category = 'fruit') SELECT name FROM fruit
```

**rusql 响应**

```
name
apple
```

**MySQL 响应**

```
name
apple
```

**缺口:** 无

**差异:** 无

### 47. ROW_NUMBER 窗口

**结果:** 缺口

**SQL**

```sql
SELECT name, ROW_NUMBER() OVER (ORDER BY price) AS rn FROM products ORDER BY rn
```

**rusql 响应**

```
name	rn
NULL	1
apple	2
milk	3
bread	4
```

**MySQL 响应**

```
name	rn
apple	1
milk	2
bread	3
```

**缺口:** 两边都成功，结果行不同。

**差异:** 单元格文本不同。

### 48. RANGE 窗口帧

**结果:** 缺口

**SQL**

```sql
SELECT id, SUM(id) OVER (ORDER BY id RANGE BETWEEN UNBOUNDED PRECEDING AND CURRENT ROW) AS s FROM products
```

**rusql 响应**

```
ERROR 1105 (HY000) at line 48: RANGE and GROUPS window frames are not supported
```

**MySQL 响应**

```
id	s
1	1
2	3
4	7
```

**缺口:** rusql 返回 errno 1105；MySQL 成功。

**差异:** MySQL 接受了这条语句，rusql 没有。


## Functions

### 49. CONCAT 和 LOWER

**结果:** 一致

**SQL**

```sql
SELECT CONCAT(LOWER(name), '!') AS label FROM products WHERE id = 1
```

**rusql 响应**

```
label
apple!
```

**MySQL 响应**

```
label
apple!
```

**缺口:** 无

**差异:** 无

### 50. 对 NULL 备注做 COALESCE

**结果:** 一致

**SQL**

```sql
SELECT COALESCE(note, 'none') AS note FROM products WHERE id = 4
```

**rusql 响应**

```
note
none
```

**MySQL 响应**

```
note
none
```

**缺口:** 无

**差异:** 无

### 51. CAST 成 CHAR

**结果:** 一致

**SQL**

```sql
SELECT CAST(price AS CHAR) AS text_price FROM products WHERE id = 2
```

**rusql 响应**

```
text_price
3.25
```

**MySQL 响应**

```
text_price
3.25
```

**缺口:** 无

**差异:** 无

### 52. NOW()

**结果:** 差异

**SQL**

```sql
SELECT NOW()
```

**rusql 响应**

```
NOW()
2026-12-15 02:58:04
```

**MySQL 响应**

```
NOW()
2026-12-15 02:58:05
```

**缺口:** 无

**差异:** 两边都有响应，文本不同。


## Types

### 53. 创建包含常用类型的表

**结果:** 一致

**SQL**

```sql
CREATE TABLE kinds (id INT PRIMARY KEY, qty BIGINT, flag TINYINT, score DOUBLE, body TEXT, when_on DATE, at_time DATETIME, payload JSON)
```

**rusql 响应**

```
(empty)
```

**MySQL 响应**

```
(empty)
```

**缺口:** 无

**差异:** 无

### 54. 插入一行类型数据

**结果:** 一致

**SQL**

```sql
INSERT INTO kinds (id, qty, flag, score, body, when_on, at_time, payload) VALUES (1, 42, 1, 1.5, 'note', '2026-12-15', '2026-12-15 10:00:00', '{"a":1}')
```

**rusql 响应**

```
(empty)
```

**MySQL 响应**

```
(empty)
```

**缺口:** 无

**差异:** 无

### 55. 读出类型行

**结果:** 差异

**SQL**

```sql
SELECT id, qty, flag, score, body, when_on, at_time, payload FROM kinds
```

**rusql 响应**

```
id	qty	flag	score	body	when_on	at_time	payload
1	42	1	1.5	note	2026-12-15	2026-12-15 10:00:00	{"a":1}
```

**MySQL 响应**

```
id	qty	flag	score	body	when_on	at_time	payload
1	42	1	1.5	note	2026-12-15	2026-12-15 10:00:00	{"a": 1}
```

**缺口:** 无

**差异:** 两边都有响应，文本不同。

### 56. JSON_EXTRACT 取值

**结果:** 一致

**SQL**

```sql
SELECT JSON_EXTRACT(payload, '$.a') AS a FROM kinds
```

**rusql 响应**

```
a
1
```

**MySQL 响应**

```
a
1
```

**缺口:** 无

**差异:** 无

### 57. 写入并读出 UTF-8 文本

**结果:** 缺口

**SQL**

```sql
INSERT INTO products (id, name, price, category) VALUES (6, '苹果', 2.50, 'fruit')
```

**rusql 响应**

```
ERROR 2013 (HY000) at line 57: Lost connection to MySQL server during query
```

**MySQL 响应**

```
(empty)
```

**缺口:** 执行这条语句时 rusql 关闭了连接。服务端在 crates/rusql-server/src/audit.rs 对字符「果」的字节中间 panic。

**差异:** MySQL 接受了这条语句，rusql 没有。

### 58. 查询 UTF-8 名称

**结果:** 缺口

**SQL**

```sql
SELECT name FROM products WHERE id = 6
```

**rusql 响应**

```
(empty)
```

**MySQL 响应**

```
name
苹果
```

**缺口:** 两边都成功，结果行不同。

**差异:** 单元格文本不同。


## Keys

### 59. 创建自增表

**结果:** 一致

**SQL**

```sql
CREATE TABLE tickets (id INT AUTO_INCREMENT PRIMARY KEY, title VARCHAR(16) NOT NULL)
```

**rusql 响应**

```
(empty)
```

**MySQL 响应**

```
(empty)
```

**缺口:** 无

**差异:** 无

### 60. 不写 id 插入

**结果:** 一致

**SQL**

```sql
INSERT INTO tickets (title) VALUES ('first')
```

**rusql 响应**

```
(empty)
```

**MySQL 响应**

```
(empty)
```

**缺口:** 无

**差异:** 无

### 61. 读取 LAST_INSERT_ID()

**结果:** 一致

**SQL**

```sql
SELECT LAST_INSERT_ID()
```

**rusql 响应**

```
LAST_INSERT_ID()
1
```

**MySQL 响应**

```
LAST_INSERT_ID()
1
```

**缺口:** 无

**差异:** 无

### 62. 创建二级索引

**结果:** 一致

**SQL**

```sql
CREATE INDEX idx_products_name ON products (name)
```

**rusql 响应**

```
(empty)
```

**MySQL 响应**

```
(empty)
```

**缺口:** 无

**差异:** 无

### 63. 按索引列查找

**结果:** 一致

**SQL**

```sql
SELECT id FROM products WHERE name = 'bread'
```

**rusql 响应**

```
id
2
```

**MySQL 响应**

```
id
2
```

**缺口:** 无

**差异:** 无

### 64. 查看索引

**结果:** 缺口

**SQL**

```sql
SHOW INDEX FROM products
```

**rusql 响应**

```
ERROR 1146 (HY000) at line 8: Table 'shop.__rusql_show_index' doesn't exist
```

**MySQL 响应**

```
Table	Non_unique	Key_name	Seq_in_index	Column_name	Collation	Cardinality	Sub_part	Packed	Null	Index_type	Comment	Index_comment	Visible	Expression
products	0	PRIMARY	1	id	A	4	NULL	NULL		BTREE			YES	NULL
products	1	idx_products_name	1	name	A	4	NULL	NULL		BTREE			YES	NULL
```

**缺口:** rusql 返回 errno 1146；MySQL 成功。

**差异:** MySQL 接受了这条语句，rusql 没有。

### 65. 唯一列并拒绝重复

**结果:** 一致

**SQL**

```sql
CREATE TABLE codes (id INT PRIMARY KEY, code VARCHAR(8) UNIQUE)
```

**rusql 响应**

```
(empty)
```

**MySQL 响应**

```
(empty)
```

**缺口:** 无

**差异:** 无

### 66. 插入两个相同的唯一值

**结果:** 缺口

**SQL**

```sql
INSERT INTO codes (id, code) VALUES (1, 'aa'), (2, 'aa')
```

**rusql 响应**

```
(empty)
```

**MySQL 响应**

```
ERROR 1062 (23000) at line 66: Duplicate entry 'aa' for key 'codes.code'
```

**缺口:** rusql 接受了这条语句；MySQL 返回 errno 1062.

**差异:** MySQL 拒绝了 rusql 执行成功的语句。


## Alter

### 67. 增加一列

**结果:** 一致

**SQL**

```sql
ALTER TABLE products ADD COLUMN active TINYINT NOT NULL DEFAULT 1
```

**rusql 响应**

```
(empty)
```

**MySQL 响应**

```
(empty)
```

**缺口:** 无

**差异:** 无

### 68. 读出新列的默认值

**结果:** 缺口

**SQL**

```sql
SELECT active FROM products WHERE id = 1
```

**rusql 响应**

```
active
NULL
```

**MySQL 响应**

```
active
1
```

**缺口:** 两边都成功，结果行不同。

**差异:** 单元格文本不同。

### 69. 删除该列

**结果:** 一致

**SQL**

```sql
ALTER TABLE products DROP COLUMN active
```

**rusql 响应**

```
(empty)
```

**MySQL 响应**

```
(empty)
```

**缺口:** 无

**差异:** 无


## Transactions

### 70. 在 shop 上开始事务

**结果:** 一致

**SQL**

```sql
BEGIN
```

**rusql 响应**

```
(empty)
```

**MySQL 响应**

```
(empty)
```

**缺口:** 无

**差异:** 无

### 71. 在事务中插入

**结果:** 缺口

**SQL**

```sql
INSERT INTO products (id, name, price, category) VALUES (7, 'temp', 9.00, 'misc')
```

**rusql 响应**

```
ERROR 1146 (HY000) at line 15: Unknown database 'shop'
```

**MySQL 响应**

```
(empty)
```

**缺口:** rusql 返回 errno 1146；MySQL 成功。

**差异:** MySQL 接受了这条语句，rusql 没有。

### 72. 读出未提交的行

**结果:** 缺口

**SQL**

```sql
SELECT name FROM products WHERE id = 7
```

**rusql 响应**

```
(empty)
```

**MySQL 响应**

```
name
temp
```

**缺口:** 两边都成功，结果行不同。

**差异:** 单元格文本不同。

### 73. 回滚事务

**结果:** 一致

**SQL**

```sql
ROLLBACK
```

**rusql 响应**

```
(empty)
```

**MySQL 响应**

```
(empty)
```

**缺口:** 无

**差异:** 无

### 74. 回滚后该行不在

**结果:** 缺口

**SQL**

```sql
SELECT COUNT(*) AS n FROM products WHERE id = 7
```

**rusql 响应**

```
(empty)
```

**MySQL 响应**

```
n
0
```

**缺口:** 两边都成功，结果行不同。

**差异:** 单元格文本不同。

### 75. 开始第二个事务

**结果:** 一致

**SQL**

```sql
BEGIN
```

**rusql 响应**

```
(empty)
```

**MySQL 响应**

```
(empty)
```

**缺口:** 无

**差异:** 无

### 76. 插入要保留的行

**结果:** 缺口

**SQL**

```sql
INSERT INTO products (id, name, price, category) VALUES (8, 'kept', 4.00, 'misc')
```

**rusql 响应**

```
ERROR 1146 (HY000) at line 20: Unknown database 'shop'
```

**MySQL 响应**

```
(empty)
```

**缺口:** rusql 返回 errno 1146；MySQL 成功。

**差异:** MySQL 接受了这条语句，rusql 没有。

### 77. 提交

**结果:** 一致

**SQL**

```sql
COMMIT
```

**rusql 响应**

```
(empty)
```

**MySQL 响应**

```
(empty)
```

**缺口:** 无

**差异:** 无

### 78. 提交后该行可见

**结果:** 缺口

**SQL**

```sql
SELECT name FROM products WHERE id = 8
```

**rusql 响应**

```
(empty)
```

**MySQL 响应**

```
name
kept
```

**缺口:** 两边都成功，结果行不同。

**差异:** 单元格文本不同。


## Constraints

### 79. 为外键创建父表

**结果:** 一致

**SQL**

```sql
CREATE TABLE parents (id INT PRIMARY KEY)
```

**rusql 响应**

```
(empty)
```

**MySQL 响应**

```
(empty)
```

**缺口:** 无

**差异:** 无

### 80. 插入父行

**结果:** 一致

**SQL**

```sql
INSERT INTO parents (id) VALUES (1)
```

**rusql 响应**

```
(empty)
```

**MySQL 响应**

```
(empty)
```

**缺口:** 无

**差异:** 无

### 81. 创建带外键的子表

**结果:** 一致

**SQL**

```sql
CREATE TABLE children (id INT PRIMARY KEY, parent_id INT, FOREIGN KEY (parent_id) REFERENCES parents (id))
```

**rusql 响应**

```
(empty)
```

**MySQL 响应**

```
(empty)
```

**缺口:** 无

**差异:** 无

### 82. 插入指向父行的子行

**结果:** 一致

**SQL**

```sql
INSERT INTO children (id, parent_id) VALUES (1, 1)
```

**rusql 响应**

```
(empty)
```

**MySQL 响应**

```
(empty)
```

**缺口:** 无

**差异:** 无

### 83. 拒绝没有父行的子行

**结果:** 差异

**SQL**

```sql
INSERT INTO children (id, parent_id) VALUES (2, 99)
```

**rusql 响应**

```
ERROR 1452 (HY000) at line 27: Cannot add or update a child row: a foreign key constraint fails (`shop`.`children`, CONSTRAINT `children_ibfk_1` FOREIGN KEY (`parent_id`) REFERENCES `parents` (`id`))
```

**MySQL 响应**

```
ERROR 1452 (23000) at line 83: Cannot add or update a child row: a foreign key constraint fails (`shop`.`children`, CONSTRAINT `children_ibfk_1` FOREIGN KEY (`parent_id`) REFERENCES `parents` (`id`))
```

**缺口:** 无

**差异:** 两边都拒绝了这条语句，errno 相同，文本不同。


## Views

### 84. 创建视图

**结果:** 一致

**SQL**

```sql
CREATE VIEW fruit AS SELECT id, name FROM products WHERE category = 'fruit'
```

**rusql 响应**

```
(empty)
```

**MySQL 响应**

```
(empty)
```

**缺口:** 无

**差异:** 无

### 85. 查询视图

**结果:** 缺口

**SQL**

```sql
SELECT name FROM fruit ORDER BY id
```

**rusql 响应**

```
id	name
1	apple
```

**MySQL 响应**

```
name
apple
苹果
```

**缺口:** 两边都成功，结果行不同。

**差异:** 列清单或单元格文本不同。

### 86. 删除视图

**结果:** 缺口

**SQL**

```sql
DROP VIEW fruit
```

**rusql 响应**

```
ERROR 1105 (HY000) at line 30: unsupported DROP type: VIEW
```

**MySQL 响应**

```
(empty)
```

**缺口:** rusql 返回 errno 1105；MySQL 成功。

**差异:** MySQL 接受了这条语句，rusql 没有。


## Prepared

### 87. 准备语句

**结果:** 一致

**SQL**

```sql
PREPARE greet FROM 'SELECT 1 AS ready'
```

**rusql 响应**

```
(empty)
```

**MySQL 响应**

```
(empty)
```

**缺口:** 无

**差异:** 无

### 88. 执行准备语句

**结果:** 一致

**SQL**

```sql
EXECUTE greet
```

**rusql 响应**

```
ready
1
```

**MySQL 响应**

```
ready
1
```

**缺口:** 无

**差异:** 无

### 89. 释放准备语句

**结果:** 一致

**SQL**

```sql
DEALLOCATE PREPARE greet
```

**rusql 响应**

```
(empty)
```

**MySQL 响应**

```
(empty)
```

**缺口:** 无

**差异:** 无


## Catalog

### 90. 在 information_schema 中找 products

**结果:** 缺口

**SQL**

```sql
SELECT TABLE_NAME FROM information_schema.TABLES WHERE TABLE_SCHEMA = 'shop' AND TABLE_NAME = 'products'
```

**rusql 响应**

```
TABLE_SCHEMA	TABLE_NAME	TABLE_TYPE
shop	children	BASE TABLE
shop	codes	BASE TABLE
shop	fruit	VIEW
shop	kinds	BASE TABLE
shop	orders	BASE TABLE
shop	parents	BASE TABLE
shop	products	BASE TABLE
shop	tickets	BASE TABLE
```

**MySQL 响应**

```
TABLE_NAME
products
```

**缺口:** 两边都成功，结果行不同。

**差异:** 列清单或单元格文本不同。

### 91. 在 information_schema 中找 name 列

**结果:** 一致

**SQL**

```sql
SELECT COLUMN_NAME, DATA_TYPE FROM information_schema.COLUMNS WHERE TABLE_SCHEMA = 'shop' AND TABLE_NAME = 'products' AND COLUMN_NAME = 'name'
```

**rusql 响应**

```
COLUMN_NAME	DATA_TYPE
name	varchar
```

**MySQL 响应**

```
COLUMN_NAME	DATA_TYPE
name	varchar
```

**缺口:** 无

**差异:** 无

### 92. 在 information_schema 中找 shop 库

**结果:** 缺口

**SQL**

```sql
SELECT SCHEMA_NAME FROM information_schema.SCHEMATA WHERE SCHEMA_NAME = 'shop'
```

**rusql 响应**

```
SCHEMA_NAME	DEFAULT_CHARACTER_SET_NAME	DEFAULT_COLLATION_NAME
rusql	utf8mb4	utf8mb4_unicode_ci
shop	utf8mb4	utf8mb4_unicode_ci
```

**MySQL 响应**

```
SCHEMA_NAME
shop
```

**缺口:** 两边都成功，结果行不同。

**差异:** 列清单或单元格文本不同。


## Cleanup

### 93. 清空 tickets

**结果:** 一致

**SQL**

```sql
TRUNCATE TABLE tickets
```

**rusql 响应**

```
(empty)
```

**MySQL 响应**

```
(empty)
```

**缺口:** 无

**差异:** 无

### 94. tickets 为空且计数重置

**结果:** 缺口

**SQL**

```sql
SELECT COUNT(*) AS n FROM tickets
```

**rusql 响应**

```
(empty)
```

**MySQL 响应**

```
n
0
```

**缺口:** 两边都成功，结果行不同。

**差异:** 单元格文本不同。

### 95. 删除表

**结果:** 一致

**SQL**

```sql
DROP TABLE codes
```

**rusql 响应**

```
(empty)
```

**MySQL 响应**

```
(empty)
```

**缺口:** 无

**差异:** 无

### 96. 被删的表已不在

**结果:** 差异

**SQL**

```sql
SELECT * FROM codes
```

**rusql 响应**

```
ERROR 1146 (HY000) at line 40: Table 'shop.codes' doesn't exist
```

**MySQL 响应**

```
ERROR 1146 (42S02) at line 96: Table 'shop.codes' doesn't exist
```

**缺口:** 无

**差异:** 两边都拒绝了这条语句，errno 相同，文本不同。

### 97. 删除数据库

**结果:** 缺口

**SQL**

```sql
DROP DATABASE shop
```

**rusql 响应**

```
ERROR 1146 (HY000) at line 41: Can't drop database 'shop'; database isn't empty
```

**MySQL 响应**

```
(empty)
```

**缺口:** rusql 返回 errno 1146；MySQL 成功。

**差异:** MySQL 接受了这条语句，rusql 没有。

### 98. USE 一个已删除的库

**结果:** 缺口

**SQL**

```sql
USE shop
```

**rusql 响应**

```
(empty)
```

**MySQL 响应**

```
ERROR 1049 (42000) at line 98: Unknown database 'shop'
```

**缺口:** rusql 接受了这条语句；MySQL 返回 errno 1049.

**差异:** MySQL 拒绝了 rusql 执行成功的语句。
