export interface Env {
  DB: D1Database;
  REPORTS: R2Bucket;
  LIMITER: RateLimit;
  GITHUB_REPO?: string;
  GITHUB_TOKEN?: string;
  ACCESS_TEAM_DOMAIN?: string;
  ACCESS_AUD?: string;
}
