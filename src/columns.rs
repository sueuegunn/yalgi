//! 履歴の列の並びと幅。グラフは左端に固定し、残りは並べ替えられる。
//! コミットメッセージの幅は、ほかの列の残りになる。

/// 列どうしの間隔
pub const GAP: f32 = 8.;
/// コミットメッセージの列に、少なくとも残す幅
const MESSAGE_WIDTH: f32 = 160.;
/// ドラッグで縮められる幅
pub const MIN_WIDTH: f32 = 42.;
const COUNT: usize = Column::ALL.len();

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Column {
    Message,
    Hash,
    Author,
    Email,
    Committer,
    AuthorDate,
    Date,
}

impl Column {
    /// 初めの並び
    pub const ALL: [Self; 7] =
        [Self::Message, Self::Hash, Self::Author, Self::Email, Self::Committer, Self::AuthorDate, Self::Date];
    /// 幅が足りないときに、先に隠す順
    const HIDING: [Self; 6] = [Self::AuthorDate, Self::Committer, Self::Email, Self::Hash, Self::Author, Self::Date];

    pub fn label(self) -> &'static str {
        match self {
            Self::Message => "Commit message",
            Self::Hash => "Hash",
            Self::Author => "User ID",
            Self::Email => "Email",
            Self::Committer => "Committer",
            Self::AuthorDate => "Author date",
            Self::Date => "Date",
        }
    }

    /// 設定のファイルに書く名前
    fn key(self) -> &'static str {
        match self {
            Self::Message => "message",
            Self::Hash => "hash",
            Self::Author => "author",
            Self::Email => "email",
            Self::Committer => "committer",
            Self::AuthorDate => "author_date",
            Self::Date => "date",
        }
    }

    fn default_width(self) -> u16 {
        match self {
            Self::Message => 0,
            Self::Hash => 68,
            Self::Author | Self::Committer => 160,
            Self::Email => 200,
            Self::AuthorDate | Self::Date => 136,
        }
    }

    /// 幅が足りないときに、隠す前に縮めてよい幅。日時とハッシュは、欠けると読めないので縮めない
    fn least_width(self, width: f32) -> f32 {
        match self {
            Self::Author | Self::Email | Self::Committer => width.min(80.),
            _ => width,
        }
    }
}

/// 列の並びと幅と、表示するかどうか
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Columns {
    order: [Column; COUNT],
    shown: [bool; COUNT],
    widths: [u16; COUNT],
    graph: u16,
}

impl Default for Columns {
    fn default() -> Self {
        Self {
            order: Column::ALL,
            shown: Column::ALL.map(|it| matches!(it, Column::Message | Column::Author | Column::Date)),
            widths: Column::ALL.map(Column::default_width),
            graph: 196,
        }
    }
}

impl Columns {
    pub fn contains(self, column: Column) -> bool {
        self.shown[column as usize]
    }

    pub fn toggle(mut self, column: Column) -> Self {
        self.shown[column as usize] ^= true;
        self
    }

    /// `column` を `next` のすぐ左へ移す。`None` なら右端へ移す。
    pub fn move_before(mut self, column: Column, next: Option<Column>) -> Self {
        if next == Some(column) {
            return self;
        }
        let mut order: Vec<_> = self.order.into_iter().filter(|it| *it != column).collect();
        let at = order.iter().position(|it| Some(*it) == next).unwrap_or(order.len());
        order.insert(at, column);
        self.order.copy_from_slice(&order);
        self
    }

    /// 幅を変える。`None` ならグラフの幅
    pub fn set_width(&mut self, column: Option<Column>, width: f32) {
        let width = width.max(MIN_WIDTH) as u16;
        match column {
            // 残りの幅になるので、決めておく幅はない
            Some(Column::Message) => {}
            Some(column) => self.widths[column as usize] = width,
            None => self.graph = width,
        }
    }

    /// いま画面に出ているとおりの列と幅にする。
    pub fn freeze(mut self, layout: &Layout) -> Self {
        self.shown = Column::ALL.map(|column| layout.width(column).is_some());
        self.set_width(None, layout.graph);
        for (column, width) in &layout.columns {
            self.set_width(Some(*column), *width);
        }
        self
    }

    /// 表示する列だけを、`other` と同じにする。
    pub fn show_same(mut self, other: &Self) -> Self {
        self.shown = other.shown;
        self
    }

    /// 左から順に `名前:幅` を並べる。表示しない列には `-` を付ける。
    pub fn format(self) -> String {
        let column = |it: Column| {
            let sign = if self.contains(it) { "" } else { "-" };
            format!("{sign}{}:{}", it.key(), self.widths[it as usize])
        };
        let columns = self.order.map(column).join(",");
        format!("graph:{},{columns}", self.graph)
    }

    pub fn parse(text: &str) -> Self {
        let mut columns = Self { shown: Column::ALL.map(|it| it == Column::Message), ..Self::default() };
        let mut order = Vec::new();
        for item in text.split(',') {
            let (name, width) = item.split_once(':').unwrap_or((item, ""));
            let (name, shown) = name.strip_prefix('-').map_or((name, true), |name| (name, false));
            let column = Column::ALL.into_iter().find(|it| it.key() == name);
            if column.is_none() && name != "graph" {
                continue;
            }
            if let Ok(width) = width.parse::<u16>() {
                columns.set_width(column, width.into());
            }
            if let Some(column) = column.filter(|it| !order.contains(it)) {
                order.push(column);
                columns.shown[column as usize] = shown || column == Column::Message;
            }
        }
        // 書かれていない列は、初めの並びの順で後ろに足す。コミットメッセージだけは先頭にする
        if !order.contains(&Column::Message) {
            order.insert(0, Column::Message);
        }
        order.extend(Column::ALL.into_iter().filter(|it| !order.contains(it)).collect::<Vec<_>>());
        columns.order.copy_from_slice(&order);
        columns
    }

    /// `row` の幅に収まるように、出す列とその幅を決める。
    ///
    /// 足りなければ名前の列を縮め、それでも足りなければ列を隠す。
    pub fn fit(mut self, row: f32) -> Layout {
        let graph = f32::from(self.graph).min(row - GAP - MESSAGE_WIDTH).max(MIN_WIDTH);
        let row = (row - graph - GAP).max(1.);
        let width = |it: Column| f32::from(self.widths[it as usize]);
        let mut hiding = Column::HIDING.into_iter();
        loop {
            let others = || self.order.into_iter().filter(|it| self.contains(*it) && *it != Column::Message);
            let gaps = GAP * others().count() as f32;
            let full: f32 = others().map(width).sum();
            let least: f32 = others().map(|it| it.least_width(width(it))).sum();
            let room = row - MESSAGE_WIDTH - gaps;
            if least > room
                && let Some(column) = hiding.next()
            {
                self.shown[column as usize] = false;
                continue;
            }
            let rate = if full > least { ((room - least) / (full - least)).clamp(0., 1.) } else { 1. };
            let fitted = |it: Column| {
                let least = it.least_width(width(it));
                (least + (width(it) - least) * rate).floor()
            };
            let message = (row - gaps - others().map(fitted).sum::<f32>()).max(1.);
            let shown = self.order.into_iter().filter(|it| self.contains(*it));
            let columns = shown.map(|it| (it, if it == Column::Message { message } else { fitted(it) })).collect();
            return Layout { graph, columns };
        }
    }
}

/// ウィンドウの幅に合わせて決めた、画面に出す列
#[derive(Debug, Default, PartialEq)]
pub struct Layout {
    pub graph: f32,
    /// 左から並べる順の、列と幅
    pub columns: Vec<(Column, f32)>,
}

impl Layout {
    pub fn width(&self, column: Column) -> Option<f32> {
        self.columns.iter().find(|(it, _)| *it == column).map(|(_, width)| *width)
    }

    /// グラフの左端から、列の左端まで
    pub fn start(&self, column: Column) -> Option<f32> {
        let index = self.columns.iter().position(|(it, _)| *it == column)?;
        Some(self.graph + GAP + self.columns[..index].iter().map(|(_, width)| width + GAP).sum::<f32>())
    }

    /// `index` 番目の列の左の境目を動かしたときに、幅を変える列。`None` ならグラフ。
    /// 境目より右の列なら、右へ動かすほど狭くなるので、向きは -1 になる。
    ///
    /// コミットメッセージの幅が残りを吸収するので、その反対側の列の幅を変えると、境目だけが動く。
    pub fn resized_by(&self, index: usize) -> (Option<Column>, f32) {
        let message = self.columns.iter().position(|(it, _)| *it == Column::Message).unwrap_or(0);
        if index <= message {
            (index.checked_sub(1).map(|left| self.columns[left].0), 1.)
        } else {
            (Some(self.columns[index].0), -1.)
        }
    }

    /// コミットメッセージを縮めて、ほかの列に回せる幅
    pub fn spare(&self) -> f32 {
        (self.width(Column::Message).unwrap_or(0.) - MESSAGE_WIDTH).max(0.)
    }
}

#[cfg(test)]
mod tests {
    use super::Column::*;
    use super::*;

    #[test]
    fn shrinks_then_hides_columns() {
        let fit = |columns: Columns, room: f32| columns.fit(196. + GAP + room);
        let columns = Columns::default();
        assert_eq!(fit(columns, 600.).columns, [(Message, 288.), (Author, 160.), (Date, 136.)]);
        assert_eq!(fit(columns, 432.).columns, [(Message, 160.), (Author, 120.), (Date, 136.)]);
        assert_eq!(fit(columns, 360.).columns, [(Message, 216.), (Date, 136.)]);
        assert_eq!(fit(columns, 200.).columns, [(Message, 200.)]);

        let all = Columns { shown: [true; COUNT], ..columns };
        for room in [310., 450., 600., 700., 900., 1200.] {
            let shown = fit(all, room).columns;
            // 余りはコミットメッセージが埋める
            assert_eq!(shown.iter().map(|(_, width)| width + GAP).sum::<f32>(), room + GAP);
            assert!(shown.contains(&(Date, 136.)) && shown[0].1 >= MESSAGE_WIDTH);
        }
        assert_eq!(fit(all, 1200.).columns.len(), COUNT);

        // グラフが広すぎても、コミットメッセージは残す
        let wide = Columns { graph: 5000, ..columns }.fit(700.);
        assert_eq!((wide.graph, &wide.columns[..]), (532., &[(Message, 160.)][..]));
    }

    #[test]
    fn moves_and_resizes_columns() {
        let columns = Columns::default().toggle(Hash).move_before(Hash, Some(Message));
        let layout = columns.fit(1000.);
        assert_eq!(layout.columns, [(Hash, 68.), (Message, 408.), (Author, 160.), (Date, 136.)]);
        assert_eq!((layout.start(Hash), layout.start(Message), layout.start(Email)), (Some(204.), Some(280.), None));
        let targets = [0, 1, 2, 3].map(|index| layout.resized_by(index));
        assert_eq!(targets, [(None, 1.), (Some(Hash), 1.), (Some(Author), -1.), (Some(Date), -1.)]);

        let moved = columns.move_before(Message, None).move_before(Date, Some(Date)).fit(1000.);
        assert_eq!(moved.columns.iter().map(|it| it.0).collect::<Vec<_>>(), [Hash, Author, Date, Message]);

        // 縮んで出ている列は、その幅のまま動かし始める
        let narrow = Columns::default().fit(636.);
        assert_eq!(narrow.width(Author), Some(120.));
        let mut frozen = Columns::default().freeze(&narrow);
        assert_eq!(frozen.fit(636.), narrow);
        frozen.set_width(Some(Author), 10.);
        assert_eq!(frozen.fit(636.).width(Author), Some(MIN_WIDTH));
    }

    #[test]
    fn survives_saving() {
        let mut columns = Columns::default().toggle(Date).toggle(Hash).move_before(Email, Some(Message));
        columns.set_width(None, 300.);
        columns.set_width(Some(Author), 99.);
        assert_eq!(Columns::parse(&columns.format()), columns);

        let partial = Columns::parse("date,unknown:3,hash:x,date:50");
        assert_eq!(partial.order[..3], [Message, Date, Hash]);
        assert_eq!(partial.shown, [true, true, false, false, false, false, true]);
        assert!(Columns::parse("-message").shown[0]);
    }
}
