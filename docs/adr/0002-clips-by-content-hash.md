# 0002: Sentences are clips named by what decides their sound

## Context

A book has thousands of sentences and a render takes hours. Work must survive a stop, and an
edit of one sentence must not cost the rest. Pauses and stress should be editable after the
fact.

## Decision

The script is cut into sentence-sized segments. Each segment is synthesised into its own clip,
named by a hash of voice, language, spoken text, instruction and take. A chapter is laid out
from its clips and its pauses on a timeline that counts samples; the mix and a peaks file are
written from that.

Pauses are silence in the mix, never part of a clip.

## Consequences

- Rendering again only speaks what has no clip. Changing a pause speaks nothing.
- Undoing an edit finds the old clip again.
- Stress and directions are part of the hash: changing them means a new take of that sentence.
- Old clips stay in the workspace so that undo is free; `symvoice clean --yes` removes the
  ones the script no longer uses, after which undoing costs a new synthesis.
- Sentence by sentence, the model does not hear the sentence before. The settings that were
  approved by ear were made this way; prosody across sentences is not attempted.
