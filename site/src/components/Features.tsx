import { ArrowRight, FileSliders, Network, Route, ScanSearch, SquareTerminal, Activity } from 'lucide-react'

export default function Features({ zh, docs }: { zh: boolean; docs: string }) {
  const topics = [
    {
      icon: FileSliders, path: 'profiles', title: zh ? '组装自己的配置' : 'Build your own profile',
      text: zh ? '从节点池选节点，组装代理组和分流规则。已有订阅也能单独加覆写，刷新后保留自己的规则。'
        : 'Choose nodes from the pool and set up groups and routes. Store custom rules in overrides so they survive subscription updates.',
      link: zh ? '配置与覆写' : 'Profiles and overrides',
    },
    {
      icon: Route, path: 'routing', title: zh ? '给不同网站选出口' : 'Choose routes by site',
      text: zh ? '让工作网站直连，其他站点走指定代理组。切换节点时，分流规则照常生效。'
        : 'Connect directly to work sites and send other traffic through a proxy group. Switch nodes without rewriting the rules.',
      link: zh ? '分流与代理模式' : 'Routing and modes',
    },
    {
      icon: Network, path: 'routing', anchor: zh ? '#什么时候用-tun' : '#when-to-use-tun', title: zh ? '接管更多应用' : 'Reach more apps',
      text: zh ? '浏览器可以使用系统代理。遇到不跟随系统代理的应用，再考虑用 TUN 接管流量。'
        : 'Start with the system proxy for your browser. For apps that ignore it, consider routing traffic through TUN.',
      link: zh ? '什么时候用 TUN' : 'When to use TUN',
    },
    {
      icon: Activity, path: 'diagnostics', title: zh ? '找出哪里慢' : 'Find the slowdown',
      text: zh ? '在测试页对比直连和代理，再到连接页查看实际命中的规则，分清是节点慢还是走错了路。'
        : 'Compare direct and proxied access in Test. Check the matched rule in Connections to distinguish a slow node from an unexpected route.',
      link: zh ? '网络排障' : 'Troubleshooting',
    },
    {
      icon: ScanSearch, path: 'capture', title: zh ? '查看请求细节' : 'Inspect a request',
      text: zh ? '调试自己的应用时，按需开启抓包。查看 HTTP 请求和响应，也能跟踪 SSE 事件和 WebSocket 消息。'
        : 'Turn on capture while debugging your app. Inspect HTTP requests and responses, SSE events and WebSocket messages.',
      link: zh ? '抓包指南' : 'Capture guide',
    },
    {
      icon: SquareTerminal, path: 'automation', title: zh ? '从终端或 AI 助手查询' : 'Ask from your tools',
      text: zh ? '用 CLI 按域名筛选活跃连接，或授权 AI 助手通过本地 MCP 读取连接状态。'
        : 'Filter active connections by domain from the CLI, or let your AI assistant inspect connection status over local MCP.',
      link: zh ? '使用 CLI 和 MCP' : 'CLI and MCP',
    },
  ]
  return (
    <section id="features" className="features" aria-label={zh ? '功能' : 'Features'}>
      {topics.map(({ icon: Icon, title, text, path, link, anchor }) => (
        <article key={title}>
          <Icon size={27} strokeWidth={1.65} />
          <h2>{title}</h2>
          <p>{text}</p>
          <a className="inline-link" href={docs + path + '/' + (anchor ?? '')}>{link} <ArrowRight size={15} /></a>
        </article>
      ))}
    </section>
  )
}
