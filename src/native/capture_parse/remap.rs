//! Compare typed parses in the coordinate system of a surviving draft.
//!
//! Map a clone, leaving every semantic field (including new fields) in the
//! equality check. A position or binding that didn't survive fails the proof.
//! Line, item, template row and list numbers are local to each draft.

use super::{
    capture_language::{
        record::{RecordFieldInput, RecordNoteLine},
        sase_block::SaseBlockIntent,
        CaptureKind, ClipSourceIdentity, ParsedCaptureItem, ParsedDependency,
        ParsedRelation,
    },
    CaptureParseItem, CaptureParseSpan, Diagnostic, GlobalDestinationParse,
    ListContext, ParseRecord, PomodoroCloseSpec, SourceRange,
};

pub(crate) struct Remap<'a> {
    pub(crate) offset: &'a dyn Fn(usize) -> Option<usize>,
    /// Source item indices, zero-based on both sides.
    pub(crate) item: &'a dyn Fn(usize) -> Option<usize>,
}

impl Remap<'static> {
    pub(crate) const IDENTITY: Self = Self {
        offset: &Some,
        item: &Some,
    };
}

impl Remap<'_> {
    fn bounds(&self, start: &mut usize, end: &mut usize) -> Option<()> {
        *start = (self.offset)(*start)?;
        *end = (self.offset)(*end)?;
        Some(())
    }

    fn pair(&self, span: &mut (usize, usize)) -> Option<()> {
        self.bounds(&mut span.0, &mut span.1)
    }

    fn optional(&self, span: &mut Option<(usize, usize)>) -> Option<()> {
        if let Some(span) = span {
            self.pair(span)?;
        }
        Some(())
    }

    fn range(&self, range: &mut SourceRange) -> Option<()> {
        self.bounds(&mut range.start, &mut range.end)
    }

    fn list(&self, list: &mut Option<ListContext>) -> Option<()> {
        if let Some(list) = list {
            self.bounds(&mut list.header_start, &mut list.header_end)?;
            list.header_line = 0;
            list.position = 0;
            list.count = 0;
        }
        Some(())
    }

    fn source(&self, source: &mut ClipSourceIdentity) -> Option<()> {
        source.line = 0;
        self.bounds(&mut source.start, &mut source.end)
    }

    fn close(&self, close: &mut PomodoroCloseSpec) -> Option<()> {
        for entry in &mut close.log {
            if let Some(source) = &mut entry.source {
                self.source(source)?;
            }
            for detail in &mut entry.detail_clips {
                if let Some(source) = &mut detail.source {
                    self.source(source)?;
                }
            }
        }
        Some(())
    }

    pub(crate) fn global(
        &self,
        mut global: GlobalDestinationParse,
    ) -> Option<GlobalDestinationParse> {
        self.range(&mut global.range)?;
        global.line = 0;
        Some(global)
    }

    fn record(&self, record: &mut ParseRecord) -> Option<()> {
        for field in &mut record.fields {
            for range in field.range.iter_mut().chain(&mut field.value_ranges) {
                self.range(range)?;
            }
        }
        for link in &mut record.links {
            self.bounds(&mut link.span.start, &mut link.span.end)?;
        }
        Some(())
    }

    fn binding(
        &self,
        item: &mut Option<usize>,
        span: &mut Option<SourceRange>,
    ) -> Option<()> {
        if let Some(index) = item {
            *index = (self.item)(*index)?;
        }
        if let Some(range) = span {
            self.range(range)?;
        }
        Some(())
    }

    pub(crate) fn wire(
        &self,
        mut it: CaptureParseItem,
    ) -> Option<CaptureParseItem> {
        it.index = 0;
        it.line_start = 0;
        it.line_end = 0;
        self.range(&mut it.range)?;
        self.list(&mut it.list)?;
        if let Some(header) = &mut it.header_range {
            self.range(header)?;
        }
        if let Some(row) = &mut it.template_row {
            row.row = 0;
            row.line = 0;
            self.range(&mut row.range)?;
            for field in &mut row.fields {
                self.range(&mut field.range)?;
            }
            if let Some(record) = &mut row.record {
                self.record(record)?;
            }
        }
        if let Some(record) = &mut it.record {
            self.record(record)?;
        }
        for dep in it.dependencies.iter_mut().chain(&mut it.blocked_tasks) {
            self.range(&mut dep.range)?;
            self.binding(&mut dep.resolved_item, &mut dep.resolved_span)?;
        }
        for rel in &mut it.relations {
            self.range(&mut rel.range)?;
            self.binding(&mut rel.resolved_item, &mut rel.resolved_span)?;
            if let Some(label) = &mut rel.label_range {
                self.range(label)?;
            }
        }
        if let Some(done) = &mut it.task_complete {
            self.range(&mut done.range)?;
        }
        if let Some(transfer) = &mut it.transfer {
            for source in &mut transfer.sources {
                self.bounds(&mut source.start, &mut source.end)?;
            }
            self.bounds(&mut transfer.arrow.start, &mut transfer.arrow.end)?;
            let dest = &mut transfer.destination;
            self.bounds(&mut dest.start, &mut dest.end)?;
        }
        if let Some(merge) = &mut it.merge_in {
            self.bounds(&mut merge.arrow.start, &mut merge.arrow.end)?;
            for source in &mut merge.sources {
                self.bounds(&mut source.start, &mut source.end)?;
            }
        }
        for target in &mut it.targets {
            self.bounds(&mut target.start, &mut target.end)?;
        }
        for moved in it.sub_bullet_moves.iter_mut().flatten() {
            self.pair(&mut moved.range)?;
        }
        for choice in it.sub_bullet_move_choices.iter_mut().flatten() {
            self.pair(&mut choice.range)?;
        }
        if let Some(close) = &mut it.pomodoro_close {
            self.close(close)?;
        }
        if let Some(past) = &mut it.pomodoro_past {
            self.close(&mut past.close)?;
        }
        Some(it)
    }

    pub(crate) fn span(
        &self,
        mut span: CaptureParseSpan,
        len: usize,
    ) -> Option<CaptureParseSpan> {
        self.bounds(&mut span.start, &mut span.end)?;
        if let Some(anchor) = &mut span.anchor {
            anchor.line = 0;
        }
        if let Some(source) = &mut span.sase_payload_source {
            source.line_start = (self.offset)(source.line_start)?;
            self.bounds(&mut source.marker_start, &mut source.marker_end)?;
            // A recipe at the cut ends at EOF, without its separator.
            if span.end == len {
                source.line_ending.clear();
            }
        }
        Some(span)
    }

    pub(crate) fn diagnostic(
        &self,
        mut diag: Diagnostic,
    ) -> Option<Diagnostic> {
        self.optional(&mut diag.range)?;
        if let Some(rewrite) = &mut diag.rewrite {
            self.bounds(&mut rewrite.start, &mut rewrite.end)?;
        }
        diag.message = unnumbered(&diag.message);
        Some(diag)
    }

    fn field(&self, field: &mut RecordFieldInput) -> Option<()> {
        self.pair(&mut field.key_range)?;
        self.pair(&mut field.value_range)
    }

    fn note_lines(&self, lines: &mut [RecordNoteLine]) -> Option<()> {
        for line in lines {
            self.pair(&mut line.range)?;
            self.optional(&mut line.clip_range)?;
            self.source(&mut line.source)?;
            self.note_lines(&mut line.children)?;
        }
        Some(())
    }

    fn relationships(
        &self,
        dependencies: &mut [ParsedDependency],
        blocked: &mut [ParsedDependency],
        relations: &mut [ParsedRelation],
    ) -> Option<()> {
        for dep in dependencies.iter_mut().chain(blocked) {
            self.optional(&mut dep.span)?;
        }
        for rel in relations {
            self.optional(&mut rel.span)?;
        }
        Some(())
    }

    pub(crate) fn strict(
        &self,
        mut it: ParsedCaptureItem,
    ) -> Option<ParsedCaptureItem> {
        it.index = (self.item)(it.index)?;
        it.line_start = 0;
        it.line_end = 0;
        self.bounds(&mut it.start, &mut it.end)?;
        self.list(&mut it.list)?;
        if let Some(fanout) = &mut it.fanout {
            fanout.line = 0;
        }
        if let Some(row) = &mut it.template_row {
            row.row = 0;
            row.line = 0;
            // All inner offsets index the expanded row, identical in both drafts.
            return Some(it);
        }
        let parsed = &mut it.parsed;
        self.relationships(
            &mut parsed.dependencies,
            &mut parsed.blocked_tasks,
            &mut parsed.relations,
        )?;
        if let Some(fresh) = &mut parsed.fresh {
            self.optional(&mut fresh.span)?;
        }
        for tag in &mut parsed.task_tags {
            self.optional(&mut tag.span)?;
        }
        if let Some(snooze) = &mut parsed.snooze {
            self.optional(&mut snooze.span)?;
        }
        if let Some(marker) = &mut parsed.type_marker {
            for span in [&mut marker.span, &mut marker.name_span] {
                self.bounds(&mut span.start, &mut span.end)?;
            }
        }
        if let Some(merge) = &mut parsed.merge_in {
            self.pair(&mut merge.arrow)?;
            for source in &mut merge.sources {
                self.bounds(&mut source.start, &mut source.end)?;
            }
        }
        for bullet in &mut parsed.sub_bullets {
            if let Some(source) = &mut bullet.source {
                self.source(source)?;
            }
            if let Some(moved) = &mut bullet.move_task {
                self.pair(&mut moved.range)?;
            }
            if let Some(choice) = &mut bullet.move_choice {
                self.pair(&mut choice.range)?;
            }
            if let Some(id) = &mut bullet.row_id {
                self.pair(&mut id.range)?;
            }
            if let Some(row) = &mut bullet.relationships {
                self.relationships(
                    &mut row.dependencies,
                    &mut row.blocked_tasks,
                    &mut row.relations,
                )?;
            }
        }
        match &mut parsed.sase_block {
            SaseBlockIntent::NoEdit => {}
            SaseBlockIntent::Clear(clear) => self.pair(&mut clear.range)?,
            SaseBlockIntent::Set(set) => {
                self.pair(&mut set.marker_range)?;
                self.pair(&mut set.block_range)?;
                self.optional(&mut set.machine_range)?;
                self.optional(&mut set.closer_range)?;
                for range in &mut set.payload_ranges {
                    self.pair(range)?;
                }
                for line in &mut set.payload_lines {
                    line.raw_start = (self.offset)(line.raw_start)?;
                    self.bounds(&mut line.start, &mut line.end)?;
                }
            }
        }
        self.kind(&mut parsed.kind)?;
        Some(it)
    }

    fn kind(&self, kind: &mut CaptureKind) -> Option<()> {
        use CaptureKind::*;
        match kind {
            Transfer {
                sources,
                arrow,
                destination,
            } => {
                for source in sources {
                    self.bounds(&mut source.start, &mut source.end)?;
                }
                self.bounds(&mut arrow.start, &mut arrow.end)?;
                self.bounds(&mut destination.start, &mut destination.end)?;
            }
            Pomodoro {
                close: Some(close), ..
            }
            | PomodoroLink {
                close: Some(close), ..
            }
            | PomodoroClose { spec: close } => self.close(close)?,
            PomodoroPast { spec } => self.close(&mut spec.close)?,
            TaskComplete {
                answer: Some(answer),
                ..
            } => {
                for field in
                    [&mut answer.answer, &mut answer.root, &mut answer.title]
                        .into_iter()
                        .flatten()
                {
                    self.field(field)?;
                }
            }
            RecordNote { intent } | RecordUpdate { intent } => {
                self.pair(&mut intent.route_range)?;
                self.optional(&mut intent.title_range)?;
                self.optional(&mut intent.stem_range)?;
                self.optional(&mut intent.clip_range)?;
                self.source(&mut intent.parent_source)?;
                for field in &mut intent.fields {
                    self.field(field)?;
                }
                for group in &mut intent.notes {
                    self.optional(&mut group.section_range)?;
                    self.optional(&mut group.section_clip_range)?;
                    if let Some(source) = &mut group.section_source {
                        self.source(source)?;
                    }
                    self.note_lines(&mut group.lines)?;
                }
            }
            Task
            | TaskWithBlockId { .. }
            | SubBullet { .. }
            | Bullet { .. }
            | Ref(_)
            | ProjectNote { .. }
            | PomodoroNote
            | Pomodoro { close: None, .. }
            | PomodoroLink { close: None, .. }
            | TaskComplete { answer: None, .. }
            | TaskToggle { .. }
            | TaskTag { .. }
            | TaskSaseBlock { .. }
            | PomodoroAdjust { .. }
            | PomodoroShift { .. }
            | PomodoroStart { .. }
            | NotePull { .. }
            | NotebookNote { .. }
            | NotebookSubNote { .. }
            | NotebookCreate { .. }
            | PomodoroSplit { .. }
            | PomodoroMerge { .. } => {}
        }
        Some(())
    }
}

/// A message without the line, item, and row numbers it names.
fn unnumbered(message: &str) -> String {
    let mut out = String::with_capacity(message.len());
    let mut rest = message;
    while let Some(at) = rest.find(|c: char| c.is_ascii_digit()) {
        let (before, after) = rest.split_at(at);
        out.push_str(before);
        let len = after.bytes().take_while(u8::is_ascii_digit).count();
        let counted = ["line ", "item ", "row ", "bullet "]
            .iter()
            .any(|word| before.ends_with(word));
        out.push_str(if counted { "#" } else { &after[..len] });
        rest = &after[len..];
    }
    out.push_str(rest);
    out
}
