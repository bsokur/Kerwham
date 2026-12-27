# Kerwham pre-publication checklist

Use this only when the owner is ready to publish. Nothing in this document performs, schedules or authorizes external publication.

## Source release

- [ ] Confirm the owner, intended public visibility and maintainers of Kerwham. Check for confusing names in the intended markets, domain availability and the intended kerwham repository. Record explicit publication authorization independently of the product decision to be open source.
- [ ] Choose the source license with the rights holder. The candidate is MIT for original project code. Add the approved text and correct copyright statement only once chosen.
- [ ] Inventory original contributions, libraries, native binaries, fonts and any sounds. Exclude private assets. Document license notices, source obligations and provenance for the exact dependencies included.
- [ ] Prepare the public README, supported OS and GPU matrix, permissions guide, build and test instructions, current limitations, contribution guide, security reporting policy, changelog and support scope.
- [ ] Link the [Git policy](../GIT.md) from the contribution guide and check that the merge strategy preserves independent changes.
- [ ] Review history and release files for personal clips, paths, device IDs, developer settings, dumps, secrets, raw traces and private tickets. Use synthetic test inputs only.
- [ ] Rehearse a clean build offline from a prepared dependency cache. Also document clean dependency acquisition. Run read-only CI checks with no signing credentials or personal benchmark machine access.
- [ ] Configure a reviewed private reporting channel before inviting reports. Verify the contribution instructions link to the actual repository. Do not promise a response period until a maintainer owns it.

- [ ] Review the [brand assets](../BRAND.md) separately from any source license. Check the raccoon artwork, distribution rights and bundled font notices. Do not claim name registration or ownership of unreserved public identifiers.

## Binary release

- [ ] Separately approve the revision, artifact contents and release destination. Keep the source tag, signed artifact identity when applicable, file hashes, release notes and rollback artifact.
- [ ] Review the actual libavformat build, supporting libraries, encoder options, FFmpeg executable, notices and corresponding source obligations. Check whether external libraries change distribution conditions. Review both the recorder-only and complete packages.
- [ ] Rehearse ordinary-user install, startup registration removal, rollback and preservation of existing settings, permissions and saved clips. Do not broaden capture after upgrade.
- [ ] Run the release suite and actual Windows hardware checks. List Windows 10 as unverified until separately qualified. Do not imply every edition has current vendor support.
- [ ] Confirm no automatic upload, consumer account, network telemetry, advertising, billing, hidden updater or background thumbnail service.

## Final record

Record the revision, rights-holder choice, evidence locations, known limitations, person approving source visibility, person approving binaries and the release or hold decision. No default approval is implied.
