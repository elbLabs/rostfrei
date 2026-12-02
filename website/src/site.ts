import { docsNavigation } from "./docs/navigation.ts"
import type { DocsNavigationEntry } from "./docs/navigation.ts"

export const site = {
  name: "rostfrei",
  title: "rostfrei: event-sourced applications in Rust",
  description:
    "Build one Rust application with a team of coding agents. Find the rule behind a decision and verify related changes against recorded outcomes with Rostfrei, an event-sourced Rust framework.",
  url: "https://elblabs.github.io/rostfrei/",
}

export interface PageMetadata {
  path: string
  title: string
  description: string
  noindex?: boolean
}

const introductions: Record<
  string,
  Pick<PageMetadata, "title" | "description">
> = {
  "": {
    title: "rostfrei docs: Introduction",
    description:
      "The rostfrei application framework: domain code, command execution, NATS messaging, HTTP routes, read models, and runtime tools.",
  },
  "getting-started": {
    title: "rostfrei docs: Getting started",
    description:
      "Use your coding agent to run an isolated bike-rental demo and inspect successful and rejected rentals through Tracer.",
  },
  "messaging/subjects": {
    title: "rostfrei docs: Subjects and streams",
    description:
      "Follow a bicycle rental through NATS subjects, durable commands, private domain-event history, public integration events, and isolated Test resources.",
  },
  "domain-macros": {
    title: "rostfrei docs: Domain macros",
    description:
      "Declare domain types and behavior contracts in Rust with rostfrei macros for aggregates, commands, events, policies, and model composition.",
  },
  "project-structure": {
    title: "rostfrei docs: Project structure",
    description:
      "Learn how rostfrei's checked project structure connects domain declarations, ownership, and behavior implementations.",
  },
  "read-models": {
    title: "rostfrei docs: Read models",
    description:
      "Declare saved query views in Rust and register domain and integration event handlers. rostfrei handles KV persistence, checkpoints, and concurrency retries.",
  },
  "read-models/nats": {
    title: "rostfrei docs: Read-model NATS setup",
    description:
      "Provision scoped NATS KV storage, configure the read-model backend, and run ordered event consumers using the application's managed connection.",
  },
  "read-models/ordering": {
    title: "rostfrei docs: Read-model ordering and recovery",
    description:
      "Understand default broker ordering, optional business versions, duplicate delivery, quarantine recovery, and rebuilding read-model generations.",
  },
  "read-models/benchmarks": {
    title: "rostfrei docs: Read-model query benchmarks",
    description:
      "Compare KV queries with replaying two connected aggregates using reproducible workloads and explicit timing boundaries.",
  },
}

function pagesForEntries(
  entries: readonly DocsNavigationEntry[]
): PageMetadata[] {
  return entries.flatMap((entry) => {
    if ("items" in entry) return pagesForEntries(entry.items)

    const isMacro = entry.slug.startsWith("domain-macros/")
    const isStructure = entry.slug.startsWith("project-structure/")
    return [
      {
        path: entry.slug ? `/docs/${entry.slug}` : "/docs",
        ...(introductions[entry.slug] ?? {
          title: `rostfrei docs: ${entry.title}${isMacro ? " macro" : isStructure ? " structure" : ""}`,
          description: isMacro
            ? `Learn how ${entry.title} describes a Rust domain contract in rostfrei, with authored code and a simplified view of the generated implementation.`
            : isStructure
              ? `Learn where ${entry.title.toLowerCase()} declarations and implementations belong in a rostfrei project, with checked ownership conventions and examples.`
              : `${entry.title}: official rostfrei documentation for developers and coding agents.`,
        }),
      },
    ]
  })
}

export const sitePages: PageMetadata[] = [
  { path: "/", title: site.title, description: site.description },
  ...docsNavigation.flatMap((section) => pagesForEntries(section.items)),
]

export function metadataForPath(pathname: string): PageMetadata {
  const path = pathname.replace(/\/+$/, "") || "/"
  return (
    sitePages.find((page) => page.path === path) ?? {
      path,
      title: "rostfrei: Page not found",
      description:
        "Find rostfrei documentation, the getting-started guide, and domain-modeling references.",
      noindex: true,
    }
  )
}

export interface PageHeadTag {
  tag: "title" | "meta" | "link"
  attrs: Record<string, string>
  children?: string
}

// Shared by the static HTML build and client-side navigation.
export function pageHeadTags(page: PageMetadata): PageHeadTag[] {
  const url = new URL(page.path.replace(/^\//, ""), site.url).href
  const tags: PageHeadTag[] = [
    { tag: "title", attrs: {}, children: page.title },
    { tag: "meta", attrs: { name: "description", content: page.description } },
    { tag: "meta", attrs: { property: "og:site_name", content: site.name } },
    { tag: "meta", attrs: { property: "og:type", content: "website" } },
    { tag: "meta", attrs: { property: "og:title", content: page.title } },
    {
      tag: "meta",
      attrs: { property: "og:description", content: page.description },
    },
    { tag: "meta", attrs: { name: "twitter:card", content: "summary" } },
    { tag: "meta", attrs: { name: "twitter:title", content: page.title } },
    {
      tag: "meta",
      attrs: { name: "twitter:description", content: page.description },
    },
  ]

  if (page.noindex) {
    tags.push({ tag: "meta", attrs: { name: "robots", content: "noindex" } })
  } else {
    tags.push(
      { tag: "link", attrs: { rel: "canonical", href: url } },
      { tag: "meta", attrs: { property: "og:url", content: url } }
    )
  }

  return tags.map((tag) => ({
    ...tag,
    attrs: { ...tag.attrs, "data-rostfrei-meta": "" },
  }))
}
