use dot_format::Shape;
use dot_render::Mark;
use glam::Vec2;

use crate::font::{CAP, text_dots, text_size};
use crate::input::{Button, Input};

/// Place d'un élément dans la fenêtre, ou point d'accroche d'un texte.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Anchor {
    #[default]
    TopLeft,
    Top,
    TopRight,
    Left,
    Centre,
    Right,
    BottomLeft,
    Bottom,
    BottomRight,
}

impl Anchor {
    fn share(self) -> Vec2 {
        let x = match self {
            Self::TopLeft | Self::Left | Self::BottomLeft => 0.0,
            Self::Top | Self::Centre | Self::Bottom => 0.5,
            Self::TopRight | Self::Right | Self::BottomRight => 1.0,
        };
        let y = match self {
            Self::TopLeft | Self::Top | Self::TopRight => 0.0,
            Self::Left | Self::Centre | Self::Right => 0.5,
            Self::BottomLeft | Self::Bottom | Self::BottomRight => 1.0,
        };
        Vec2::new(x, y)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Style {
    /// Taille d'un point de lettre, en points d'interface.
    pub scale: f32,
    pub color: [u8; 4],
    pub shape: Shape,
    /// Point du texte placé à la position demandée.
    pub anchor: Anchor,
    /// Couleur de l'ombre portée, transparente pour s'en passer.
    pub shadow: [u8; 4],
}

impl Default for Style {
    fn default() -> Self {
        Self {
            scale: 1.0,
            color: [255; 4],
            shape: Shape::Square,
            anchor: Anchor::TopLeft,
            shadow: [0, 0, 0, 160],
        }
    }
}

impl Style {
    pub fn colored(color: [u8; 4]) -> Self {
        Self { color, ..Self::default() }
    }

    pub fn scaled(mut self, scale: f32) -> Self {
        self.scale = scale;
        self
    }

    pub fn anchored(mut self, anchor: Anchor) -> Self {
        self.anchor = anchor;
        self
    }

    pub fn shaped(mut self, shape: Shape) -> Self {
        self.shape = shape;
        self
    }
}

/// Interface d'un jeu, à redessiner à chaque image.
///
/// Les distances sont en points d'interface, depuis le coin haut gauche. Un point d'interface
/// couvre un nombre entier de pixels, choisi pour que la fenêtre en compte environ
/// [`Hud::LINES`] en hauteur.
#[derive(Debug, Default)]
pub struct Hud {
    pub(crate) marks: Vec<Mark>,
    size: Vec2,
    unit: f32,
}

impl Hud {
    pub const LINES: f32 = 360.0;

    pub(crate) fn begin(&mut self, pixels: Vec2) {
        self.marks.clear();
        self.unit = (pixels.y / Self::LINES).floor().max(1.0);
        self.size = pixels / self.unit;
    }

    /// Largeur et hauteur de la fenêtre.
    pub fn size(&self) -> Vec2 {
        self.size
    }

    /// Pixels couverts par un point d'interface.
    pub fn unit(&self) -> f32 {
        self.unit
    }

    /// Position du pointeur, dans la même mesure que l'interface.
    pub fn pointer(&self, input: &Input) -> Vec2 {
        input.mouse() / self.unit
    }

    /// Point de la fenêtre à `margin` de ses bords.
    pub fn at(&self, anchor: Anchor, margin: f32) -> Vec2 {
        let share = anchor.share();
        self.size * share + margin * (Vec2::ONE - share * 2.0)
    }

    pub fn dot(&mut self, centre: Vec2, size: f32, color: [u8; 4], shape: Shape) {
        self.push(centre, Vec2::splat(size), color, shape);
    }

    pub fn rect(&mut self, corner: Vec2, size: Vec2, color: [u8; 4]) {
        self.push(corner + size * 0.5, size, color, Shape::Square);
    }

    /// Jauge horizontale, remplie dans la proportion donnée.
    pub fn bar(&mut self, corner: Vec2, size: Vec2, share: f32, color: [u8; 4], back: [u8; 4]) {
        let filled = (size.x * share.clamp(0.0, 1.0)).round();
        self.rect(corner, Vec2::new(filled, size.y), color);
        self.rect(corner + Vec2::X * filled, Vec2::new(size.x - filled, size.y), back);
    }

    /// Écrit un texte, sur plusieurs lignes s'il contient des retours. Rend son coin et sa taille.
    pub fn text(&mut self, position: Vec2, text: &str, style: &Style) -> (Vec2, Vec2) {
        let size = text_size(text).as_vec2() * style.scale;
        let share = style.anchor.share();
        let corner = ((position - size * share) * self.unit).round() / self.unit;
        let mut write = |shift: f32, color: [u8; 4]| {
            text_dots(text, share.x, |spot| {
                let centre = (spot.as_vec2() + 0.5 + shift) * style.scale;
                self.push(corner + centre, Vec2::splat(style.scale), color, style.shape);
            });
        };
        if style.shadow[3] > 0 {
            write(1.0, style.shadow);
        }
        write(0.0, style.color);
        (corner, size)
    }

    /// Bouton centré sur une position. Rend vrai à l'image où l'on clique dessus.
    pub fn button(&mut self, input: &Input, centre: Vec2, width: f32, label: &str) -> bool {
        let size = Vec2::new(width, CAP as f32 + 11.0);
        let corner = (centre - size * 0.5).round();
        let pointer = self.pointer(input);
        let is_under = pointer.cmpge(corner).all() && pointer.cmplt(corner + size).all();
        let back = if is_under { [70, 110, 190, 230] } else { [24, 28, 40, 200] };
        self.rect(corner, size, back);
        self.text(centre.round(), label, &Style::default().anchored(Anchor::Centre));
        is_under && input.pressed(Button::Left)
    }

    fn push(&mut self, centre: Vec2, size: Vec2, color: [u8; 4], shape: Shape) {
        self.marks.push(Mark {
            position: centre * self.unit,
            size: size * self.unit,
            color,
            shape,
        });
    }
}

#[cfg(test)]
mod tests {
    use glam::Vec2;

    use super::{Anchor, Hud, Style};
    use crate::input::{Button, Input};

    fn hud(width: f32, height: f32) -> Hud {
        let mut hud = Hud::default();
        hud.begin(Vec2::new(width, height));
        hud
    }

    #[test]
    fn l_interface_garde_ses_proportions_sur_les_ecrans_courants() {
        for (width, height, unit) in
            [(1280.0, 720.0, 2.0), (1920.0, 1080.0, 3.0), (3840.0, 2160.0, 6.0)]
        {
            let hud = hud(width, height);
            assert_eq!((hud.unit(), hud.size()), (unit, Vec2::new(640.0, 360.0)));
        }
        assert_eq!(hud(200.0, 100.0).unit(), 1.0);
    }

    #[test]
    fn un_texte_reste_dans_la_fenetre_quel_que_soit_son_ancrage() {
        let mut hud = hud(1920.0, 1080.0);
        for anchor in [Anchor::TopLeft, Anchor::Centre, Anchor::Right, Anchor::BottomRight] {
            let place = hud.at(anchor, 4.0);
            hud.text(place, "Éveil\ndu monde", &Style::default().anchored(anchor));
        }
        let limit = Vec2::new(1920.0, 1080.0);
        assert!(
            hud.marks
                .iter()
                .all(|mark| mark.position.cmpge(Vec2::ZERO).all()
                    && mark.position.cmple(limit).all())
        );
    }

    #[test]
    fn un_bouton_repond_au_clic_dans_ses_limites() {
        let mut input = Input::default();
        input.point(Vec2::new(960.0, 540.0));
        input.press(Button::Left);
        let mut hud = hud(1920.0, 1080.0);
        assert!(hud.button(&input, Vec2::new(320.0, 180.0), 80.0, "Jouer"));
        assert!(!hud.button(&input, Vec2::new(320.0, 220.0), 80.0, "Quitter"));
    }
}
