import { defineConfig } from 'vitepress'

const repo = 'https://github.com/forby-dev/forby'
const origin = 'https://forby-dev.github.io'
const base = '/forby/'
const sidebar = (ru: boolean) => {
  const p = ru ? '/ru/guide/' : '/guide/'
  return [
    { text: ru ? 'Начало работы' : 'Getting started', items: [
      { text: ru ? 'О Forby' : 'Introduction', link: p },
      { text: ru ? 'Установка' : 'Installation', link: p + 'install' },
      { text: ru ? 'Подключение' : 'Connecting', link: p + 'connect' }
    ] },
    { text: ru ? 'Справочник' : 'Reference', items: [
      { text: ru ? 'Подписки и протоколы' : 'Subscriptions and protocols', link: p + 'profiles' },
      { text: ru ? 'Режимы подключения' : 'Connection modes', link: p + 'modes' },
      { text: ru ? 'Решение проблем' : 'Troubleshooting', link: p + 'troubleshooting' },
      { text: ru ? 'Сборка из исходников' : 'Build from source', link: p + 'build' }
    ] }
  ]
}

export default defineConfig({
  base,
  title: 'Forby',
  description: 'Native Xray Core VPN and proxy client built with Rust and GPUI.',
  sitemap: { hostname: origin },
  transformHead({ pageData }) {
    const path = pageData.relativePath.replace(/index\.md$/, '').replace(/\.md$/, '.html')
    const en = path.replace(/^ru\//, '')
    return [
      ['link', { rel: 'canonical', href: origin + base + path }],
      ['link', { rel: 'alternate', hreflang: 'en', href: origin + base + en }],
      ['link', { rel: 'alternate', hreflang: 'ru', href: origin + base + 'ru/' + en }],
      ['link', { rel: 'alternate', hreflang: 'x-default', href: origin + base + en }],
      ['meta', { property: 'og:site_name', content: 'Forby' }],
      ['meta', { property: 'og:title', content: pageData.title + ' | Forby' }],
      ['meta', { property: 'og:description', content: pageData.description }],
      ['meta', { property: 'og:url', content: origin + base + path }]
    ]
  },
  themeConfig: {
    socialLinks: [{ icon: 'github', link: repo }],
    search: { provider: 'local' },
    footer: { message: 'Forby · Rust / GPUI / Xray Core' }
  },
  locales: {
    root: {
      label: 'English',
      lang: 'en',
      themeConfig: {
        nav: [
          { text: 'Guide', link: '/guide/' },
          { text: 'Download', link: '/guide/install' },
          { text: 'Releases', link: repo + '/releases' }
        ],
        sidebar: { '/guide/': sidebar(false) },
        editLink: { pattern: repo + '/edit/main/website/docs/:path', text: 'Edit on GitHub' }
      }
    },
    ru: {
      label: 'Русский',
      lang: 'ru',
      description: 'Нативный VPN и прокси-клиент Xray Core на Rust и GPUI.',
      themeConfig: {
        nav: [
          { text: 'Документация', link: '/ru/guide/' },
          { text: 'Скачать', link: '/ru/guide/install' },
          { text: 'Релизы', link: repo + '/releases' }
        ],
        sidebar: { '/ru/guide/': sidebar(true) },
        outline: { label: 'На этой странице' },
        docFooter: { prev: 'Предыдущая страница', next: 'Следующая страница' },
        editLink: { pattern: repo + '/edit/main/website/docs/:path', text: 'Редактировать на GitHub' },
        darkModeSwitchLabel: 'Оформление',
        sidebarMenuLabel: 'Меню',
        returnToTopLabel: 'Наверх'
      }
    }
  }
})
