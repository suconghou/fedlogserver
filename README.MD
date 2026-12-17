
## 环境变量

> ADDR  默认值 127.0.0.1:8080
>
> MONGODB_URI
> 
> MONGODB_DATABASE
> 
> AUTH_KEY , 如果有值则启用ws和aggregate接口鉴权
>

配置 `MONGODB_URI` 和 `MONGODB_DATABASE`后，开启db功能

```bash
export MONGODB_URI='mongodb://192.168.0.3/test?authSource=admin&appName=ws' MONGODB_DATABASE="test"
```

## 查询

### 关键词与正则搜索

沿用 `GET /stat/error_log/aggregate/{group}`。以下为解码后的查询参数，发送时请对键和值分别做 URL 编码。

| 参数 | 匹配范围 |
|---|---|
| `$like=超时` | 任意顶层字符串字段的值包含“超时”。不搜索字段名，也不递归展开对象或数组 |
| `$like.message=timeout` | 指定字段包含“timeout”，忽略大小写 |
| `$like.context.detail=C\+\+` | 用点路径搜索嵌套字段中的字面量 `C++` |
| `type=error&$like.url=/pay&$like.message=超时&$count=num` | 同时满足三个条件的事件数 |
| `$like=超时&$group=$type&$limit=10` | 搜索后按 type 分组，返回前 10 组 |

字段名由上报数据决定，无需预先注册。`$like` 按 MongoDB 正则表达式匹配，默认忽略大小写，无需加 `.*`。例如 `a.b` 匹配 `acb` 和 `a.b`，只想匹配字面量时写 `a\.b`。不同条件之间是 AND，同一个参数名只传一次。原有 `message=timeout` 仍是精确匹配。

表达式限 1–64 个字符，不能全为空白或含 NUL。无效表达式或非法字段路径返回 HTTP 400。包含关键词的查询设置了 5 秒 MongoDB 执行时间上限。已知字段时优先指定字段，并用 `$gt` 和 `$lt` 缩小时间范围。

**特殊的键**

以`$`开头的键有特殊含义

$gt 开始时间，秒

$lt 结束时间，秒

$count 计数模式，统计符合结果的条数，此键的值作为下标

$group 分组模式，值为`$`开头的字段，统计此字段的分组，不是`$`开头效果等同于`$count`，可以使用包含`%`的时间表示按照时间分组，例如：`%m-%d %H`

$sort 对结果按照字段排序，当值是`$`开头则为升序，否则为降序

$limit 限制返回的大小，值应为数字，区间1-1000

$skip 跳过多少条数据，值应为数字，区间1-1000

**特殊的值**

$exists 代表添加过滤条件，此键必须存在

> 如果值为空（key不是以`$`开头），代表添加过滤条件，此键不存在

$addToSet 分组模式下有效，代表分组时需要附加收集的键值

$project 代表响应数据需要保留此字段，键以`$`开头为保留，否则不保留

其他不以`$`开头的键值对，表示普通过滤条件，等值匹配

