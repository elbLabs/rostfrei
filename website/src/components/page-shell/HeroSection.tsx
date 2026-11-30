import { Link } from "@tanstack/react-router"
import { DuckMascot } from "@rostfrei/ui/brand"

export function HeroSection() {
  return (
    <section className="hero" aria-labelledby="intro-title">
      <div className="hero-heading">
        <h1 id="intro-title" className="page-title">
          Build one Rust application with a team of coding agents.
        </h1>
        <DuckMascot className="hero-duck" alt="" />
      </div>
      <p className="hero-description">
        Use the domain model to find who owns a business rule. When two agents
        change related features, run the real handlers and inspect their recorded
        decisions in Tracer. The next reviewer can check their work without either chat.
      </p>
      <div className="hero-actions">
        <Link
          to="/docs/$"
          params={{ _splat: "getting-started" }}
          hash="try-two-changes-in-parallel"
          className="text-link"
        >
          Try two changes in parallel
        </Link>
      </div>
    </section>
  )
}
