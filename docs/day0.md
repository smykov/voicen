# Day 0 — before the first line of code

<!-- The release-prep checklist of this project (process.release.prep; on with profile fast).
     Before the first release, red-tests and implement wait until every item is done or n/a.
     - [ ] open   - [x] done   - [-] n/a: <why>
     Keep the items that apply to this release, add the project's own, mark the rest n/a with
     a reason. The tag release/first on the commit that went out ends it.
     Items for an app store release are examples: replace them with what this product needs
     (a domain and hosting for a web service, a package registry for a library, ...). -->

## Name and identity

- [ ] Product name checked: free in the target stores or registries, no conflicting trademark
- [ ] Package / bundle id (or domain, package name) chosen and recorded in `docs/decisions.md`

## Accounts and keys

- [ ] Developer or publisher account exists and the owner can sign in
- [ ] Signing key or deploy credentials created, stored outside the repository, and named in `docs/ai-policy.md` as not for agents

## Listing and legal

- [ ] Store card or landing page drafted: name, short and long description, screenshots planned
- [ ] Privacy policy published at a URL the listing can link
- [ ] Personal data: what is collected, where it is stored; the notice or registration your jurisdiction requires

## Release path

- [ ] The build that goes out is produced by one command (or CI job), and that command is in `CLAUDE.md`
- [ ] Who uploads, and how the uploaded commit gets the tag `release/first`
