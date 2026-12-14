# Java 分析示例

在 OpenIDEA 中打开本目录，使用 Atlas 更新目录后分析 `src` 或 `pom.xml`。
该示例只包含 8 个 Java 源文件；Atlas 分析不需要执行 Maven，也不需要下载项目依赖。

建议从 `App.main` 进入 `OrderService`，查看构造器、重载方法、字段类型、
`extends BaseService`、`implements OrderRepository`、`@Audited` 与 `Order` record。
关系来自已提供源码的语法候选，接口接收者调用指向接口声明；运行时选择哪个实现仍未知。
JDK 集合属于外部类型，在缺少其源码/类路径时不虚构内部调用目标。

若另外需要运行此示例，可在 Java 17 或更新的 JDK 下使用自己的 Maven 环境编译；
本次插件验证仅静态读取此目录。
