#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Clip {
    pub start: i64,
    pub end: i64,
}
impl Clip {
    pub fn len(self) -> i64 {
        self.end - self.start
    }
}
#[derive(Clone, Default, PartialEq, Eq)]
struct State {
    clips: Vec<Clip>,
    selected: usize,
}
#[derive(Default)]
pub struct Timeline {
    state: State,
    undo: Vec<State>,
    redo: Vec<State>,
}
impl Timeline {
    pub fn reset(&mut self, duration: i64) {
        *self = Self::default();
        if duration > 0 {
            self.state.clips.push(Clip {
                start: 0,
                end: duration,
            });
        }
    }
    pub fn clips(&self) -> &[Clip] {
        &self.state.clips
    }
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
    pub fn selected(&self) -> usize {
        self.state.selected
    }
    /// Adjacent pieces of the same source share one decoder and audio clock.
    pub fn run_end(&self) -> usize {
        let mut end = self.selected();
        while end + 1 < self.clips().len() && self.clips()[end].end == self.clips()[end + 1].start {
            end += 1;
        }
        end
    }
    pub fn select(&mut self, i: usize) {
        if i < self.clips().len() {
            self.state.selected = i;
        }
    }
    pub fn clip(&self) -> Option<Clip> {
        self.clips().get(self.selected()).copied()
    }
    pub fn total(&self) -> i64 {
        self.clips().iter().map(|c| c.len()).sum()
    }
    pub fn offset(&self, i: usize) -> i64 {
        self.clips()[..i].iter().map(|c| c.len()).sum()
    }
    pub fn locate(&self, t: i64) -> Option<(usize, i64)> {
        let mut pos = t.max(0);
        for (i, c) in self.clips().iter().enumerate() {
            if pos < c.len() || i + 1 == self.clips().len() {
                return Some((i, c.start + pos.min(c.len() - 1)));
            }
            pos -= c.len();
        }
        None
    }
    fn save(&mut self) {
        if self.undo.len() == 100 {
            self.undo.remove(0);
        }
        self.undo.push(self.state.clone());
        self.redo.clear();
    }
    pub fn trim(&mut self, r: Clip) {
        if let Some(c) = self.clip() {
            if c != r && r.start >= 0 && r.end > r.start {
                self.save();
                let i = self.selected();
                self.state.clips[i] = r;
            }
        }
    }
    pub fn split(&mut self, t: i64) {
        if let Some(c) = self.clip() {
            if self.clips().len() < 100 && t > c.start && t < c.end {
                self.save();
                let i = self.selected();
                self.state.clips[i].end = t;
                self.state.clips.insert(
                    i + 1,
                    Clip {
                        start: t,
                        end: c.end,
                    },
                );
                self.select(i + 1);
            }
        }
    }
    pub fn add(&mut self, c: Clip) {
        if self.clips().len() < 100 && c.len() > 0 {
            self.save();
            let i = (self.selected() + 1).min(self.clips().len());
            self.state.clips.insert(i, c);
            self.select(i);
        }
    }
    pub fn remove(&mut self) {
        if self.clip().is_some() {
            self.save();
            let i = self.selected();
            self.state.clips.remove(i);
            self.state.selected = i.min(self.clips().len().saturating_sub(1));
        }
    }
    pub fn reorder(&mut self, to: usize) {
        let i = self.selected();
        if i != to && to < self.clips().len() {
            self.save();
            let c = self.state.clips.remove(i);
            self.state.clips.insert(to, c);
            self.select(to);
        }
    }
    pub fn undo(&mut self) {
        if let Some(s) = self.undo.pop() {
            self.redo.push(std::mem::replace(&mut self.state, s));
        }
    }
    pub fn redo(&mut self) {
        if let Some(s) = self.redo.pop() {
            self.undo.push(std::mem::replace(&mut self.state, s));
        }
    }
}
pub fn nearest(frames: &[i64], t: i64) -> i64 {
    let i = frames.partition_point(|&p| p < t);
    match (i.checked_sub(1).and_then(|n| frames.get(n)), frames.get(i)) {
        (Some(&a), Some(&b)) => {
            if t - a <= b - t {
                a
            } else {
                b
            }
        }
        (Some(&a), None) => a,
        (None, Some(&b)) => b,
        _ => t,
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn vfr_and_fractional_edits() {
        let f = [0, 16683, 50050, 66733, 133467];
        assert_eq!(nearest(&f, 50048), 50050);
        let mut s = Timeline::default();
        s.reset(133467);
        s.split(16683);
        s.trim(Clip {
            start: 50050,
            end: 66733,
        });
        s.reorder(0);
        assert_eq!(s.locate(16683), Some((1, 0)));
        assert_eq!(s.total(), 33366);
        s.undo();
        assert_eq!(s.clip().unwrap().start, 50050);
        s.redo();
        assert_eq!(s.selected(), 0);
    }
}
