# 前端开发规范

当前工程统一使用 Nuxt UI 4 与用户分享主题。此要求优先于原版客户端的颜色、字体、圆角与控件外观；原版的功能、信息结构、布局要素和交互合同继续保留。

## 主题与组件

- 唯一人工主题数据为 `design/theme.json`，来源为 `design/theme-source.json`。颜色、默认 variants 从 app.config.ts 派生，CSS通过 `npm run theme:generate` 生成。修改主题需要用户明确授权并同步真实来源。
- 通用交互直接使用 Nuxt UI 的 UButton、UInput、UTextarea、USelect、UCheckbox、USwitch、UModal、USlideover 等。不要新增原生通用控件、手写弹层或只转发属性的 AppButton 类包装，不混用其它组件库。
- 按钮默认 outline，输入默认 subtle。导航、图标按钮、危险操作可以显式选择业务语义 variant/color。不要用旧CSS覆盖组件背景、边框、圆角和交互状态。
- 颜色用 `--ui-*` 或 Nuxt UI 语义类，如 `text-muted`、`bg-default`。不硬编码hex、rgb、named颜色或Tailwind固定调色板。非圆形圆角用 `--ui-radius` 派生。布局、图表几何、文档与表格语义可保留，样式同样使用主题变量。
- 所有图标使用本地Heroicons，字体使用本地Google Sans及系统中文回退。不添加运行时CDN、远程字体或图标API依赖。

## 行为合同

- USelect为combobox。items的空值需要在UI边界映射，不能把哨兵值发到API。保留number ID、被删除选项、disabled和原筛选语义。
- 数组选择用成员布尔值与幂等成员更新，不把数组v-model直接绑定布尔开关。区分编辑草稿与服务端已保存值。
- 弹层保存中必须阻止Escape、遮罩和关闭按钮。使用库的焦点管理，验收关闭后焦点归还。
- UInput暴露inputRef、UTextarea暴露textareaRef。编辑器光标、选区、补全和快捷键须在真实浏览器验证，不把组件实例强转为DOM元素。
- 页面有加载、空、失败和恢复状态。保留请求版本门控，不能用样式迁移修改API、授权、隐私或索引行为。

## 必须执行的检查

`npm run check:ui`会枚举现有及新增Vue/CSS/脚本，拒绝原生通用控件、旧皮肤、主题绕过和派生配置漂移。`npm run build`自动执行该检查。不要删规则、移动代码到不扫描目录或扩大豁免以通过检查。

交付前运行 `npm run typecheck`、`npm run build` 与对应真实浏览器回归。保留可访问名称和测试标识，测试使用实际combobox/checkbox/dialog交互。静态检查不代替界面与功能验收。确需原生专用控件的例外，先记录具体用途和证据，再在最小范围审查，不能整文件豁免。

全套前端回归使用 `node verify/nuxt-ui-suite.mjs`，从工程根目录顺序执行。资源策略的五分钟观察与其它服务启动、模型检查或推理互斥；独立HTTP端口与SQLite目录不能隔离共享Ollama实例。
