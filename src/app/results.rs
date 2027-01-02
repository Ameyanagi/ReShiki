//! One exhaustive table of async completions, their owners and modal admissions.

use super::Message;

/// Who receives a completion: the tab that started the work, or the app.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Owner {
    Document,
    App,
}

/// Every async completion kind. A new result-bearing message must map to one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Completion {
    /// EngineDone.
    Engine,
    /// Optimization(WorkerDone).
    Optimization,
    /// Models3d(Generated | Refined | ParentNamed).
    Models3d,
    /// Studio3d async completions (ImportedFile | CleanFinished | ComputeFinished | SavedInput).
    Studio3d,
    /// Studio3d document save completion (SavedStudioDoc).
    Studio3dSave,
    /// Nmr(Finished | Exported).
    Nmr,
    /// Xtb(Event | Palette(Exported)): a calculation's progress and finish,
    /// and the results table's export.
    Xtb,
    /// Cube(Built), which releases the shared mesh worker slot.
    CubeMesh,
    /// Exported.
    Export,
    /// File picks, previews, destinations and saves belong to the shared batch dialog.
    #[cfg_attr(
        target_arch = "wasm32",
        expect(dead_code, reason = "File batches are desktop only")
    )]
    CompoundBatch,
    /// FigureExported.
    FigureExport,
    /// Encoder availability, file picking and worker completion for the export dialog.
    #[cfg(not(target_arch = "wasm32"))]
    GifExport,
    /// Printing(Prepared | Finished).
    Printing,
    /// DrawingStyle(Loaded | Saved).
    DrawingStyle,
    /// Assistant(Poll | Done).
    AssistantDocument,
    /// LabelsReady.
    Labels,
    /// Mapping(Ready).
    Mapping,
    /// Reaction(NotebookRead) only reads a snapshot and updates the preview.
    Notebook,
    /// InspectorAction(PropertiesCalculated | DrawnPropertiesCalculated).
    Properties,
    /// Imports(Loaded).
    Imports,
    /// Naming(Finished | Generated | CaptionNamed) and Labels(LocantsFinished).
    Naming,
    /// ClipboardRead, ClipboardWritten, CopyAsPrepared, CopyAsWritten and
    /// Equipment(PartsListCopied).
    Clipboard,
    /// Pasted.
    Pasted,
    /// Pictures(Loaded).
    Pictures,
    /// Assistant(Connected | PreferencesSaved | ImageRead | TextPasted | SetupHelpOpened).
    #[cfg_attr(
        any(target_arch = "wasm32", feature = "desktop-lite"),
        expect(dead_code, reason = "This edition has no assistant connection")
    )]
    AssistantApp,
    /// Templates(Finished | Imported | WarningAcknowledged).
    Templates,
    /// Generic(Expanded).
    Generic,
    /// Autosaved.
    Autosave,
    /// Saved.
    Save,
    /// FilePrepared.
    FilePrepared,
    /// ThemeFile(Loaded | Saved).
    ThemeFile,
    /// Equipment(Imported | Exported | Linked | LibrariesLoaded).
    PieceLibrary,
    /// Opened, the legacy file-open receipt.
    Opened,
    /// OfficePrepared.
    OfficePrepared,
    /// Updates(Checked | Saved | Prepared | RecoveryCleared | Restarted | Opened).
    Updates,
    /// Accessibility(Geometry | Snapshot | Installed | Published).
    Accessibility,
    /// Recovery(Finished), delivered before tab routing and modal gates.
    Recovery,
    /// Settings previews and imports, delivered before tab routing and modal gates.
    Settings,
    /// Desktop(Ready | Finished | Office).
    #[cfg(any(windows, target_os = "linux"))]
    Desktop,
    /// MacFiles(Open), the native file-open receipt.
    #[cfg(target_os = "macos")]
    MacFiles,
    /// Agent(Request), answered before tab routing and modal gates.
    #[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
    Agent,
    /// FileFeedback(FullOpened), delivered before the modal gates.
    #[cfg(feature = "desktop-lite")]
    FullOpened,
}

impl Completion {
    fn owner(self) -> Owner {
        match self {
            Self::Engine
            | Self::Optimization
            | Self::Models3d
            | Self::Studio3d
            | Self::Nmr
            | Self::Xtb
            | Self::Export
            | Self::FigureExport
            | Self::Printing
            | Self::DrawingStyle
            | Self::AssistantDocument
            | Self::Labels
            | Self::Mapping
            | Self::Notebook
            | Self::Properties
            | Self::Imports
            | Self::Naming
            | Self::Clipboard
            | Self::Pasted
            | Self::Pictures => Owner::Document,
            Self::AssistantApp
            | Self::Templates
            | Self::Generic
            | Self::Autosave
            | Self::Save
            | Self::Studio3dSave
            | Self::FilePrepared
            | Self::ThemeFile
            | Self::PieceLibrary
            | Self::Opened
            | Self::CompoundBatch
            | Self::OfficePrepared
            | Self::Updates
            | Self::Accessibility
            | Self::Recovery
            | Self::CubeMesh
            | Self::Settings => Owner::App,
            #[cfg(not(target_arch = "wasm32"))]
            Self::GifExport => Owner::App,
            #[cfg(any(windows, target_os = "linux"))]
            Self::Desktop => Owner::App,
            #[cfg(target_os = "macos")]
            Self::MacFiles => Owner::App,
            #[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
            Self::Agent => Owner::App,
            #[cfg(feature = "desktop-lite")]
            Self::FullOpened => Owner::App,
        }
    }
}

/// A modal gate's column in the admission table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Modal {
    /// atom_text::background, also used by color_popover::keeps_open.
    AtomText,
    /// gates::preview_passthrough, used by the 3D preview.
    Preview,
    /// optimization_gate, the 3D preview.
    Optimization,
    /// updates::background, while the update dialog owns input.
    UpdatesDialog,
}

/// Which modal gates let a completion through. Each row decides every modal.
struct Admission {
    atom_text: bool,
    preview: bool,
    optimization: bool,
    updates_dialog: bool,
}

const NOWHERE: Admission = Admission {
    atom_text: false,
    preview: false,
    optimization: false,
    updates_dialog: false,
};

fn admission(completion: Completion) -> Admission {
    match completion {
        // Models3d drops its result itself while a modal is open, so its
        // pending job is cleared in every modal.
        Completion::Engine
        | Completion::Models3d
        | Completion::Studio3d
        | Completion::Nmr
        | Completion::Xtb
        | Completion::Export
        | Completion::CompoundBatch
        | Completion::FigureExport
        | Completion::Notebook
        | Completion::Naming
        | Completion::Clipboard
        | Completion::Opened => Admission {
            atom_text: true,
            preview: true,
            optimization: true,
            updates_dialog: true,
        },
        Completion::Printing | Completion::Imports | Completion::Pictures => Admission {
            atom_text: true,
            preview: false,
            optimization: true,
            updates_dialog: true,
        },
        Completion::AssistantDocument | Completion::AssistantApp | Completion::Properties => {
            Admission {
                atom_text: true,
                preview: false,
                optimization: true,
                updates_dialog: true,
            }
        }
        Completion::Optimization
        | Completion::DrawingStyle
        | Completion::Labels
        | Completion::Mapping
        | Completion::Pasted
        | Completion::ThemeFile => Admission {
            atom_text: false,
            preview: false,
            optimization: true,
            updates_dialog: true,
        },
        // Library files and folders never touch the drawing.
        Completion::PieceLibrary => Admission {
            atom_text: true,
            preview: true,
            optimization: true,
            updates_dialog: true,
        },
        Completion::Save | Completion::Studio3dSave => Admission {
            atom_text: true,
            preview: true,
            optimization: true,
            updates_dialog: false,
        },
        Completion::Updates => Admission {
            atom_text: true,
            preview: false,
            optimization: true,
            updates_dialog: false,
        },
        Completion::Autosave | Completion::FilePrepared => Admission {
            atom_text: false,
            preview: false,
            optimization: true,
            updates_dialog: false,
        },
        // early_results_gate handles Templates, and discards Generic while any of these modals
        // is open (generic_expansion_blocked), so no modal gate sees them.
        Completion::Templates | Completion::Generic => NOWHERE,
        // Handled before modal admission.
        Completion::OfficePrepared
        | Completion::Accessibility
        | Completion::Recovery
        | Completion::CubeMesh
        | Completion::Settings => NOWHERE,
        #[cfg(not(target_arch = "wasm32"))]
        Completion::GifExport => NOWHERE,
        #[cfg(any(windows, target_os = "linux"))]
        Completion::Desktop => NOWHERE,
        #[cfg(target_os = "macos")]
        Completion::MacFiles => NOWHERE,
        #[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
        Completion::Agent => NOWHERE,
        #[cfg(feature = "desktop-lite")]
        Completion::FullOpened => NOWHERE,
    }
}

/// Whether a message is an async completion, and who owns it. Owner::Document is
/// tabs::document_result: deferred while exiting, delivered to its originating tab.
pub(super) fn async_result(message: &Message) -> Option<Owner> {
    completion(message).map(Completion::owner)
}

/// Whether `modal` lets this completion through. Non-completions are never admitted here;
/// each gate lists its own lifecycle messages.
pub(super) fn admitted(modal: Modal, message: &Message) -> bool {
    let Some(completion) = completion(message) else {
        return false;
    };
    let admission = admission(completion);
    match modal {
        Modal::AtomText => admission.atom_text,
        Modal::Preview => admission.preview,
        Modal::Optimization => admission.optimization,
        Modal::UpdatesDialog => admission.updates_dialog,
    }
}

/// No wildcard arms: a new Message variant or sub-action fails to compile until classified.
fn completion(message: &Message) -> Option<Completion> {
    match message {
        Message::Recovery(action) => match action {
            super::recovery_manager::Action::Discovered(..)
            | super::recovery_manager::Action::Loaded(..)
            | super::recovery_manager::Action::Finished(..) => Some(Completion::Recovery),
            #[cfg(target_arch = "wasm32")]
            super::recovery_manager::Action::OwnersReady(..) => Some(Completion::Recovery),
            super::recovery_manager::Action::Show
            | super::recovery_manager::Action::Toggle(..)
            | super::recovery_manager::Action::RestoreSelected
            | super::recovery_manager::Action::RestoreAll
            | super::recovery_manager::Action::Discard
            | super::recovery_manager::Action::ConfirmDiscard
            | super::recovery_manager::Action::Close
            | super::recovery_manager::Action::DismissReceipt => None,
            #[cfg(not(target_arch = "wasm32"))]
            super::recovery_manager::Action::OpenFolder => None,
        },
        Message::Settings(action) => {
            use super::settings_page::Action;
            match action {
                Action::Preview(..)
                | Action::CloseUps(..)
                | Action::JournalStyleLoaded(..)
                | Action::ColorThemeLoaded(..) => Some(Completion::Settings),
                Action::Open(..)
                | Action::Close
                | Action::Section(..)
                | Action::Query(..)
                | Action::ClearQuery
                | Action::NewCanvas(..)
                | Action::DrawingFocus(..)
                | Action::KeyboardDrawing(..)
                | Action::DativeArrows(..)
                | Action::ApplyDativeStyle
                | Action::DrawingUnit(..)
                | Action::EnergyUnit(..)
                | Action::UpdateProfileUnits
                | Action::Model3dMethod(..)
                | Action::CopyBackground(..)
                | Action::ExportBackground(..)
                | Action::Custom(..)
                | Action::AddColor
                | Action::CloseColor
                | Action::ColorInput(..)
                | Action::SaveColor
                | Action::PickColor(..)
                | Action::CopyDpi(..)
                | Action::ExportDpi(..)
                | Action::ChemDrawFormat(..)
                | Action::Restore(..)
                | Action::Mlip(..)
                | Action::DefaultJournalPreset(..)
                | Action::DefaultColorTheme(..)
                | Action::ImportJournalStyle
                | Action::ImportColorTheme => None,
            }
        }
        Message::Accessibility(action) => {
            use super::accessibility::Action;
            match action {
                Action::Geometry(..)
                | Action::Snapshot(..)
                | Action::Installed(..)
                | Action::Published(..) => Some(Completion::Accessibility),
                // Dispatch wraps a routed message; its inner message is classified there.
                Action::Window(..)
                | Action::Refresh
                | Action::Native(..)
                | Action::Dispatch(..) => None,
            }
        }
        Message::InspectorAction(action) => {
            use super::inspector::Action;
            match action {
                Action::PropertiesCalculated(..) | Action::DrawnPropertiesCalculated(..) => {
                    Some(Completion::Properties)
                }
                Action::IdentityCopied(..) => Some(Completion::Clipboard),
                Action::Section(..)
                | Action::BackPage
                | Action::DismissMolecule
                | Action::CopyIdentity(_)
                | Action::Isotope(_)
                | Action::NameIdentity
                | Action::AddIdentityName
                | Action::ModelControls(_)
                | Action::Figure(..)
                | Action::FigureMenu(..)
                | Action::ResolutionMenu(..)
                | Action::ExportEditable(..)
                | Action::PublicationCopy
                | Action::ExportBackground(..)
                | Action::ExportModel(..)
                | Action::StlOptions(..)
                | Action::StlSize(..)
                | Action::Chemical(..)
                | Action::ChemicalMenu(..)
                | Action::RefreshProperties
                | Action::RefreshPropertiesFor(..)
                | Action::Centroid
                | Action::Attachment(..)
                | Action::DepthBonds
                | Action::RingArc
                | Action::ImplicitSmartsBond
                | Action::StereoGroup(_)
                | Action::RenumberStereoGroups => None,
            }
        }
        Message::Nmr(action) => {
            use super::nmr::Action;
            match action {
                Action::Finished(..) | Action::Exported(..) => Some(Completion::Nmr),
                Action::Open
                | Action::Close
                | Action::Dock
                | Action::Undock
                | Action::Predict(..)
                | Action::ToggleCollapsed
                | Action::ToggleDetails
                | Action::ToggleSources
                | Action::TogglePlot
                | Action::ToggleLabels
                | Action::LabelMode(..)
                | Action::LabelMenu(..)
                | Action::Moving(..)
                | Action::Resizing(..)
                | Action::Move(..)
                | Action::Resize(..)
                | Action::ResetPosition
                | Action::RenderedSize(..)
                | Action::SelectRow(..)
                | Action::SelectMarker(..)
                | Action::Copy
                | Action::Export => None,
            }
        }
        Message::Updates(action) => {
            use super::updates::Action;
            match action {
                Action::Checked(..)
                | Action::Saved(..)
                | Action::Prepared(..)
                | Action::RecoveryCleared
                | Action::Restarted(..)
                | Action::Opened(..) => Some(Completion::Updates),
                Action::Show(..)
                | Action::Check(..)
                | Action::Channel(..)
                | Action::Portable
                | Action::Automatic(..)
                | Action::Download
                | Action::Install
                | Action::OpenSettings
                | Action::CopyVersion
                | Action::OpenAboutLink(_)
                | Action::OpenDataFolder
                | Action::Poll => None,
            }
        }
        Message::Reaction(action) => {
            use super::reactions::Action;
            match action {
                Action::NotebookRead(..) => Some(Completion::Notebook),
                Action::Open
                | Action::Choose(..)
                | Action::Assign(..)
                | Action::ClearSelected
                | Action::Unlink
                | Action::SelectAll
                | Action::SelectParticipant(..)
                | Action::Export(..)
                | Action::Preview
                | Action::ColorByOrigin
                | Action::ColorSetting(..)
                | Action::ClearColors
                | Action::ReadNotebook
                | Action::SelectStep(..)
                | Action::SaveNotebook => None,
            }
        }
        Message::Mapping(action) => {
            use super::reaction_mapping::Action;
            match action {
                Action::Ready(..) => Some(Completion::Mapping),
                Action::Open
                | Action::Text(..)
                | Action::Apply
                | Action::Clear
                | Action::Pair
                | Action::Show(..)
                | Action::Position
                | Action::ResetPositions
                | Action::Auto
                | Action::ApplyProposal
                | Action::Dismiss
                | Action::ReviewPair(..)
                | Action::Align => None,
            }
        }
        Message::Generic(action) => {
            use super::generic::Action;
            match action {
                Action::Expanded { .. } => Some(Completion::Generic),
                Action::Expand
                | Action::ExpandComponent(..)
                | Action::RepeatLabel(..)
                | Action::Pattern(..)
                | Action::DefineRepeat(..)
                | Action::ClearRepeat(..)
                | Action::LabelX(..)
                | Action::LabelY(..)
                | Action::ApplyLabelOffset(..)
                | Action::PositionLabel
                | Action::AutomaticLabel(..) => None,
            }
        }
        Message::DrawingStyle(action) => {
            use super::document_styles::Action;
            match action {
                Action::Loaded(..) | Action::Saved(..) => Some(Completion::DrawingStyle),
                Action::Open
                | Action::Cancel
                | Action::Apply
                | Action::Preset(..)
                | Action::Custom
                | Action::Source(..)
                | Action::Name(..)
                | Action::Font(..)
                | Action::ChargeBeforeRadical(..)
                | Action::HydrogenIsotopes(..)
                | Action::Input(..)
                | Action::CommitField(..)
                | Action::DisplayUnit(..)
                | Action::Advanced(..)
                | Action::CenterChainDoubleBonds(..)
                | Action::TwoWedgeStereocentres(..)
                | Action::RingFusionHydrogens(..)
                | Action::WavyUnknownAlkenes(..)
                | Action::Matching(..)
                | Action::Scale(..)
                | Action::Load
                | Action::Save(..)
                | Action::SavedStyle(..)
                | Action::SaveStyle
                | Action::RenameStyle
                | Action::DeleteStyle
                | Action::ExportMenu(..) => None,
            }
        }
        Message::Models3d(action) => {
            match action {
                #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
                super::models3d::Action::Refined(..)
                | super::models3d::Action::SeededRefined(..) => Some(Completion::Models3d),
                #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
                super::models3d::Action::Cancel => None,
                super::models3d::Action::Generated(..)
                | super::models3d::Action::ParentNamed(..) => Some(Completion::Models3d),
                super::models3d::Action::Show(..)
                | super::models3d::Action::ShowAndFocus(..)
                | super::models3d::Action::Update
                | super::models3d::Action::Regenerate
                | super::models3d::Action::Set(..)
                | super::models3d::Action::SlideEnd
                | super::models3d::Action::Unchanged
                | super::models3d::Action::Flatten
                | super::models3d::Action::Layout(..) => None,
            }
        }
        Message::Studio3d(action) => {
            use super::studio3d::Action;
            match action {
                Action::ImportedFile(..)
                | Action::ImportedReferenceOverlay(..)
                | Action::ExportFinished(..)
                | Action::ImportedNebProduct(..)
                | Action::EnsembleFinished(..)
                | Action::HpcSubmitted(..)
                | Action::HpcQueuePolled(..)
                | Action::CleanFinished(..)
                | Action::ComputeFinished(..)
                | Action::SavedInput(..) => Some(Completion::Studio3d),
                Action::SavedStudioDoc(..) => Some(Completion::Studio3dSave),
                #[cfg(not(target_arch = "wasm32"))]
                Action::OrbitalFinished(..) | Action::MdProgress(..) => Some(Completion::Studio3d),
                #[cfg(not(target_arch = "wasm32"))]
                Action::RunOrbitals
                | Action::SelectOrbital(..)
                | Action::SetOrbitalIsovalue(..)
                | Action::ToggleOrbital
                | Action::CancelOrbitals => None,
                #[cfg(not(target_arch = "wasm32"))]
                Action::RunScan(..) | Action::DownloadMlip(..) | Action::EnablePet => None,
                #[cfg(test)]
                Action::NudgeSelected(..) => None,
                Action::ToggleStudio
                | Action::OpenNewTab
                | Action::OpenLinkedFromSelection
                | Action::OpenLinkedModel(_)
                | Action::SendTo2d
                | Action::SendWithPhosphines { .. }
                | Action::OpenHelp
                | Action::Undo
                | Action::Redo
                | Action::SelectPage(..)
                | Action::SetTool(..)
                | Action::SetActiveElement(..)
                | Action::SetElementGeometry(..)
                | Action::SetPeriodicPicker(..)
                | Action::PickPeriodicElement(..)
                | Action::SetBuildPalette(..)
                | Action::SelectFragmentCategory(..)
                | Action::SelectFragmentKind(..)
                | Action::SetFragmentAttachSite(..)
                | Action::AttachActiveFragmentToSelected
                | Action::CopyCluster
                | Action::PasteCluster
                | Action::SetClusterHeight(..)
                | Action::SetClusterTilt(..)
                | Action::SetClusterAzimuth(..)
                | Action::SetClusterSite(..)
                | Action::ApplyCluster
                | Action::CancelCluster
                | Action::SetTransformAxis(..)
                | Action::SetTransformAngle(..)
                | Action::SetTransformStep(..)
                | Action::RotateSelection(..)
                | Action::MoveSelection(..)
                | Action::CopyGroup
                | Action::ClearCopiedGroup
                | Action::AttachCopiedGroup { .. }
                | Action::QuickCleanGeometry
                | Action::CancelClean
                | Action::ToggleRelaxAfterEdit
                | Action::RelaxNow
                | Action::SmartSelect(..)
                | Action::ReverseSelection
                | Action::DuplicateSelected
                | Action::InvertStereocenter
                | Action::SymmetrizeStructure
                | Action::SetAtomCharge(..)
                | Action::SetAtomMagmomInput(..)
                | Action::SetAtomIsotopeInput(..)
                | Action::ApplyAtomProperties
                | Action::ToggleInternalFreeze
                | Action::SetScanStepsInput(..)
                | Action::SetScanStepSizeInput(..)
                | Action::AddInternalScan
                | Action::RemoveInternalConstraint(..)
                | Action::SelectClashPair(..)
                | Action::SetRenderStyle(..)
                | Action::CycleLabelMode
                | Action::ToggleHydrogens
                | Action::ToggleBondOrders
                | Action::TogglePolyhedra
                | Action::ToggleLook
                | Action::ToggleShowCell
                | Action::ToggleSection(_)
                | Action::ToggleCanvasTheme
                | Action::SetColorTheme(..)
                | Action::TogglePerspective
                | Action::LookAlong(..)
                | Action::FitCamera
                | Action::ViewportSize(..)
                | Action::ViewportInput(..)
                | Action::Viewport(..)
                | Action::SelectAtomFromList(..)
                | Action::SetAtomFilter(..)
                | Action::SetMeasurementAtom(..)
                | Action::SetAtomTableFractional(..)
                | Action::SetAtomTablePage(..)
                | Action::SetAtomCoord(..)
                | Action::ApplyAtomCoords
                | Action::ClearSelection
                | Action::SelectAllAtoms
                | Action::CloseContextMenu
                | Action::CopySelectedXyz
                | Action::ContextAddValence
                | Action::ResetView
                | Action::SubstituteSelected(..)
                | Action::ToggleFreezeSelected
                | Action::BondLengthInput(..)
                | Action::ApplyBondLength
                | Action::BondAngleInput(..)
                | Action::ApplyBondAngle
                | Action::DihedralInput(..)
                | Action::ApplyDihedral
                | Action::SetCoordEnd1Mode(..)
                | Action::SetCoordEnd2Mode(..)
                | Action::SlideBondLength(..)
                | Action::SlideBondAngle(..)
                | Action::SlideDihedral(..)
                | Action::EndSliderDrag
                | Action::SetSelectedBond(..)
                | Action::RemoveSelectedBond
                | Action::DeleteSelected
                | Action::AddHydrogens
                | Action::RemoveHydrogens
                | Action::DetectBonds
                | Action::CenterStructure
                | Action::LoadPreset(..)
                | Action::EditParticle(..)
                | Action::CreateNanoparticle
                | Action::Phase(..)
                | Action::ImportFile
                | Action::SetPeriodic(..)
                | Action::CellField(..)
                | Action::ApplyCellParameters
                | Action::SetRepeat(..)
                | Action::ResetRepeat
                | Action::SetCopyOpacity(..)
                | Action::BakeSupercell
                | Action::SetMiller(..)
                | Action::SetMillerPreset(..)
                | Action::SetSlabLayers(..)
                | Action::CleaveMillerSlab
                | Action::ToggleMillerPreview
                | Action::SetAdsorbateSite(..)
                | Action::SetAdsorbateKind(..)
                | Action::SetAdsorbateHeight(..)
                | Action::SetAdsorbateTilt(..)
                | Action::PlaceAdsorbate
                | Action::ToggleAdsorptionSites
                | Action::ReduceCellMinkowski
                | Action::SetInterfaceTopPreset(..)
                | Action::SetInterfaceGap(..)
                | Action::BuildInterfaceSlab
                | Action::AlignFrameToStart
                | Action::SetDopeFrom(..)
                | Action::SetDopeTo(..)
                | Action::SetDopeCount(..)
                | Action::ApplyDoping
                | Action::CreateVacancy
                | Action::SetInterstitialElement(..)
                | Action::InsertInterstitial
                | Action::SetSolventKind(..)
                | Action::SetSolventCount(..)
                | Action::PackSolvent
                | Action::SetSlabBottomInput(..)
                | Action::PositionSlab(..)
                | Action::SetVacuumInput(..)
                | Action::AddVacuumSlab
                | Action::WrapToCell
                | Action::SetBackendFamily(..)
                | Action::CellInput(..)
                | Action::MlipInput(..)
                | Action::ToggleMlipModels
                | Action::SetMlipModel(..)
                | Action::SetupMlipWorker(..)
                | Action::SetForceField(..)
                | Action::SetXtbMethod(..)
                | Action::SetComputeTask(..)
                | Action::SetDevice(..)
                | Action::SetNativeDevice(..)
                | Action::SetNativeTight(..)
                | Action::SetFmaxInput(..)
                | Action::SetStepsInput(..)
                | Action::SetTempInput(..)
                | Action::UseHeatCoolExample
                | Action::SetMdScheduleInput(..)
                | Action::SetMdTimestepInput(..)
                | Action::SetWorkerCmd(..)
                | Action::TestMlipWorker
                | Action::CopyWorkerCmd
                | Action::ToggleProtocolPreview
                | Action::ToggleForceVectors
                | Action::ResultInput(..)
                | Action::ScrubTrajectory(..)
                | Action::ApplyTrajectoryFrame
                | Action::ReturnToWorkingStructure
                | Action::RevertTrajectory
                | Action::RunCompute
                | Action::SelectMode(..)
                | Action::ToggleModeAnimation
                | Action::SetModeAmplitude(..)
                | Action::ModeTick(..)
                | Action::RunLocalPreview
                | Action::CancelCompute
                | Action::SetInputFormat(..)
                | Action::ApplyQcTemplate(..)
                | Action::SetQcJob(..)
                | Action::InputField(..)
                | Action::SetDirectCoords(..)
                | Action::SelectInputFile(..)
                | Action::SelectInputPage(..)
                | Action::CopyActiveInput
                | Action::ExportTrajectory
                | Action::SaveActiveInput
                | Action::SaveInputBundle
                | Action::SetSterimolFromSelection
                | Action::UnpinSterimolAxis
                | Action::SwapSterimolAxis
                | Action::ToggleSterimolAxes
                | Action::SetBuriedCenterAtom(..)
                | Action::UnpinBuriedCenter
                | Action::ToggleBuriedVolume
                | Action::AlignBuriedVolume
                | Action::SetBuriedRadius(..)
                | Action::SlideBuriedRadius(..)
                | Action::ToggleBuriedIncludeH
                | Action::PickBuried(..)
                | Action::UseBuriedSelection
                | Action::ExcludeBuriedPicks(..)
                | Action::ResetBuriedPicks
                | Action::SetSolidAngleMode(..)
                | Action::ToggleSolidShadow
                | Action::AlignSolidAngle { .. }
                | Action::ToggleTolmanCone
                | Action::AlignTolmanCone
                | Action::SetTolmanObserved(..)
                | Action::SetTolmanMode(..)
                | Action::SnapshotReferenceOverlay
                | Action::ImportReferenceOverlay
                | Action::SetReferenceFromFrame0
                | Action::ClearReferenceOverlay
                | Action::ToggleShowReferenceOverlay
                | Action::ToggleOverlayHeavyOnly
                | Action::ApplyOverlayAlignment
                | Action::SetTrajectoryPlotMode(..)
                | Action::SetRdfPair(..)
                | Action::ExportAnimationGif
                | Action::ExportAnimationPngs
                | Action::SetConformerStarts(..)
                | Action::SetConformerWindow(..)
                | Action::CompareConformerToBest
                | Action::ExportConformersXyz
                | Action::ToggleNebSources
                | Action::CaptureNebTab(..)
                | Action::CreateNebProductTab
                | Action::OpenNebPair
                | Action::SetNebReactant
                | Action::SetNebProduct
                | Action::ImportNebProduct
                | Action::Import2dTsResult(..)
                | Action::SwapNebEndpoints
                | Action::ClearNebEndpoints
                | Action::SetNebImages(..)
                | Action::PreviewNebIdpp
                | Action::JumpToNebTs
                | Action::OpenNebInInput
                | Action::SetNebInputMode(..)
                | Action::ConvertToPrimitiveCell
                | Action::ConvertToConventionalCell
                | Action::HexagonalToOrthorhombic
                | Action::SetStrainField(..)
                | Action::ApplyCellStrain
                | Action::SetDedupeTol(..)
                | Action::RemoveDuplicateAtoms
                | Action::SetShellRadius(..)
                | Action::ToggleShellWholeMolecules
                | Action::ExtractSphericalShell
                | Action::SetPolymerMonomerA(..)
                | Action::SetPolymerMonomerB(..)
                | Action::SetPolymerArch(..)
                | Action::SetPolymerTacticity(..)
                | Action::SetPolymerDegree(..)
                | Action::BuildPolymerChain
                | Action::SetSelectedLayer(..)
                | Action::ClearAllLayers
                | Action::SetSpinInput(..)
                | Action::ApplySelectedSpin
                | Action::SyncZMatrixFromStructure
                | Action::SetZMatrixInput(..)
                | Action::ApplyZMatrix
                | Action::CopyZMatrix
                | Action::BatchAddCurrent
                | Action::BatchAddTrajectory
                | Action::BatchLoadEntry(..)
                | Action::BatchRemoveEntry(..)
                | Action::BatchClear
                | Action::ExportBatchProject
                | Action::SetHpcScheduler(..)
                | Action::SetHpcHost(..)
                | Action::SetHpcRemoteDir(..)
                | Action::SetHpcPartition(..)
                | Action::SetHpcWalltime(..)
                | Action::CopyHpcScript
                | Action::SubmitHpcRemote
                | Action::PollHpcQueue => None,
            }
        }
        Message::Optimization(action) => {
            use super::optimization::Action;
            match action {
                Action::WorkerDone(..) => Some(Completion::Optimization),
                Action::Begin
                | Action::Mode(..)
                | Action::Field(..)
                | Action::Coordination(..)
                | Action::Start
                | Action::Stop
                | Action::Apply
                | Action::Cancel
                | Action::PinSelected
                | Action::UnpinSelected
                | Action::ClearPins
                | Action::ShowOriginal(..)
                | Action::Rotate(..)
                | Action::Roll(..)
                | Action::DepthEnhancement(..)
                | Action::ClearDepthAppearance => None,
            }
        }
        Message::Printing(action) => {
            use super::printing::Action;
            match action {
                Action::InvalidSnapshot(..) | Action::Prepared(..) | Action::Finished(..) => {
                    Some(Completion::Printing)
                }
                Action::Start(..) => None,
            }
        }
        Message::Pictures(action) => {
            use super::pictures::Action;
            match action {
                Action::Loaded(..) => Some(Completion::Pictures),
                Action::Replace
                | Action::Width(..)
                | Action::Height(..)
                | Action::Lock(..)
                | Action::Resize(..)
                | Action::RestoreAspect => None,
            }
        }
        #[cfg(any(target_arch = "wasm32", feature = "desktop-lite"))]
        Message::Assistant(action) => matches!(action, super::assistant::Action::Poll)
            .then_some(Completion::AssistantDocument),
        #[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
        Message::Assistant(action) => {
            use super::assistant::Action;
            match action {
                Action::Connected(..)
                | Action::LocalConnected(..)
                | Action::SetupHelpOpened(..)
                | Action::ImageRead { .. }
                | Action::TextPasted { .. }
                | Action::PreferencesSaved(..) => Some(Completion::AssistantApp),
                Action::Poll | Action::Done { .. } => Some(Completion::AssistantDocument),
                Action::Open
                | Action::Connect
                | Action::Local(..)
                | Action::LocalUrl(..)
                | Action::SetupHelp(..)
                | Action::CopySignInCommand
                | Action::ImageExample
                | Action::Input(..)
                | Action::Paste { .. }
                | Action::OpenImage
                | Action::ClearImage
                | Action::ViewImage(..)
                | Action::SetPrompt(..)
                | Action::Model(..)
                | Action::Menu(..)
                | Action::Search(..)
                | Action::ChatScrolled { .. }
                | Action::JumpToResult
                | Action::Effort(..)
                | Action::Tier(..)
                | Action::Replace(..)
                | Action::AutoApply(..)
                | Action::Send
                | Action::Retry
                | Action::Improve
                | Action::PreviewTarget(..)
                | Action::PreviewEdit(..)
                | Action::Stop
                | Action::Reset
                | Action::Apply
                | Action::Reject => None,
            }
        }
        Message::LabelsReady(..) => Some(Completion::Labels),
        Message::Labels(action) => {
            use super::atom_labels::Action;
            match action {
                Action::LocantsFinished(..) => Some(Completion::Naming),
                Action::Scope(..)
                | Action::Carbons(..)
                | Action::Hydrogens(..)
                | Action::Charges(..)
                | Action::Position(..)
                | Action::Attachment(..)
                | Action::Stereo(..)
                | Action::StereoGroups(..)
                | Action::DlDescriptors(..)
                | Action::MarkUndefined(..)
                | Action::UndefinedXi(..)
                | Action::SteroidAlphaBeta(..)
                | Action::RomanStereoParentheses(..)
                | Action::AxialDescriptors(..)
                | Action::Seed(..)
                | Action::Number
                | Action::IupacLocants
                | Action::RingAtomsOnly(..)
                | Action::CancelLocants
                | Action::ReplaceLocants
                | Action::ClearNumbers
                | Action::Text(..)
                | Action::ApplyText
                | Action::Size(..)
                | Action::ApplySize
                | Action::ToolbarStyle
                | Action::PositionIndicators
                | Action::ResetPositions
                | Action::ResetOverrides => None,
            }
        }
        Message::Templates(action) => {
            use super::template_library::Action;
            match action {
                Action::Imported(..) | Action::Finished(..) | Action::WarningAcknowledged(..) => {
                    Some(Completion::Templates)
                }
                Action::Browse
                | Action::Forward
                | Action::Search(..)
                | Action::InsertQuery
                | Action::AddMenu(_)
                | Action::SearchAll
                | Action::Filter(..)
                | Action::Collection(..)
                | Action::Name(..)
                | Action::Category(..)
                | Action::BeginSave
                | Action::EditDetails
                | Action::SaveDetails
                | Action::CancelDetails
                | Action::Replace
                | Action::Remove
                | Action::Restore
                | Action::Favorite(..)
                | Action::Anchor(..)
                | Action::Connection(..)
                | Action::RememberAnchor
                | Action::Repeat(..)
                | Action::Import
                | Action::Export
                | Action::Reload => None,
            }
        }
        Message::Imports(action) => {
            use super::import::Action;
            match action {
                // A chosen file belongs to the drawing it was chosen for.
                Action::Loaded(..) | Action::Cif(..) | Action::Read(..) | Action::SvgRead(..) => {
                    Some(Completion::Imports)
                }
                Action::InputKind(..)
                | Action::Clear
                | Action::Edit(..)
                | Action::ReplaceText(..)
                | Action::Menu(..)
                | Action::ExamplesMenu(..)
                | Action::Choose
                | Action::ChooseSvg
                | Action::Files(..)
                | Action::Hovered(..)
                | Action::Dropped(..)
                | Action::Left => None,
            }
        }
        Message::Naming(action) => {
            use super::naming::Action;
            match action {
                #[cfg(target_arch = "wasm32")]
                Action::Refresh => None,
                Action::Finished(..) | Action::Generated(..) | Action::CaptionNamed(..) => {
                    Some(Completion::Naming)
                }
                Action::NameDraft(..)
                | Action::Rename(..)
                | Action::NameRow(..)
                | Action::Name(..)
                | Action::PeptideSequence(..)
                | Action::ClearName
                | Action::Cancel
                | Action::Resolve
                | Action::Generate
                | Action::ShowMoleculeName(..)
                | Action::HideMoleculeName(..)
                | Action::Smiles(..)
                | Action::UpdatePreview
                | Action::RestorePreview
                | Action::PreviewEdit(..)
                | Action::Acknowledge(..)
                | Action::Insert
                | Action::InsertName
                | Action::AddNameBelow(..)
                | Action::NumberByLocants(..)
                | Action::HoverLocant { .. }
                | Action::PreviewOpen(..)
                | Action::DetailsOpen(..)
                | Action::CopyName
                | Action::CopyFormattedName
                | Action::Caption
                | Action::Alias(..)
                | Action::OpenPanel(..)
                | Action::AskOnline
                | Action::ConfirmOnline(..)
                | Action::DismissOnline
                | Action::OpenOnlineSource
                | Action::WriteUnknownStereo(_) => None,
            }
        }
        Message::Equipment(super::equipment::Action::PartsListCopied { .. }) => {
            Some(Completion::Clipboard)
        }
        Message::Equipment(action) if action.completes() => Some(Completion::PieceLibrary),
        Message::ThemeFile(action) => {
            use super::theme_files::Action;
            match action {
                Action::Loaded(..) | Action::Saved(..) => Some(Completion::ThemeFile),
                Action::Choose(..) | Action::Import => None,
            }
        }
        Message::CopyAsPrepared(..)
        | Message::CopyAsWritten(..)
        | Message::IrFigure(super::ir_figure::Action::CaptionCopied(..))
        | Message::ClipboardWritten { .. }
        | Message::ClipboardRead { .. } => Some(Completion::Clipboard),
        Message::Pasted(..) => Some(Completion::Pasted),
        Message::Autosaved(..) => Some(Completion::Autosave),
        Message::EngineDone { .. } | Message::EngineFinished { .. } => Some(Completion::Engine),
        Message::Opened(..) => Some(Completion::Opened),
        Message::FilePrepared(..) => Some(Completion::FilePrepared),
        #[cfg(not(target_arch = "wasm32"))]
        Message::Orca(super::files::orca::Action::Finished(..)) => Some(Completion::FilePrepared),
        #[cfg(not(target_arch = "wasm32"))]
        Message::Orca(super::files::orca::Action::Cancel(..)) => None,
        Message::Cube(super::cube::Action::Built(..)) => Some(Completion::CubeMesh),
        Message::Cube(super::cube::Action::Edit(..) | super::cube::Action::RangeText(..)) => None,
        Message::OfficePrepared(..) => Some(Completion::OfficePrepared),
        #[cfg(any(windows, target_os = "linux"))]
        Message::Desktop(action) => {
            use super::desktop::Action;
            match action {
                Action::Ready | Action::Finished | Action::Office(..) => Some(Completion::Desktop),
                Action::Request(..) | Action::Poll => None,
            }
        }
        #[cfg(target_arch = "wasm32")]
        Message::Host(_) | Message::SaveDownload(_) | Message::Opening => None,
        #[cfg(target_os = "macos")]
        Message::MacFiles(action) => {
            use super::macos_files::Action;
            match action {
                Action::Open(..) => Some(Completion::MacFiles),
            }
        }
        #[cfg(any(target_os = "macos", test))]
        Message::MacMenu(_) => None,
        #[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
        Message::Agent(action) => match action {
            super::agent::Action::Request(..) => Some(Completion::Agent),
            super::agent::Action::Answer { .. }
            | super::agent::Action::Banner(..)
            | super::agent::Action::Scope(..)
            | super::agent::Action::PickScope(..)
            | super::agent::Action::Pill
            | super::agent::Action::ClosePopover
            | super::agent::Action::HidePopover
            | super::agent::Action::Armed
            | super::agent::Action::Revoke(..)
            | super::agent::Action::Disconnect(..) => None,
            #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
            super::agent::Action::AllowConnections(..) => None,
        },
        Message::Saved(..) => Some(Completion::Save),
        #[cfg(not(target_arch = "wasm32"))]
        Message::SaveAsPicked(..) | Message::SaveAsPath(..) => None,
        Message::Exported(..) | Message::QcExport(super::qc_export::Action::Saved(..)) => {
            Some(Completion::Export)
        }
        #[cfg(not(target_arch = "wasm32"))]
        Message::CompoundBatch(action) => {
            use super::compound_numbers::batch::Action;
            match action {
                Action::Picked(..)
                | Action::Previewed(..)
                | Action::Parent(..)
                | Action::Saved(..) => Some(Completion::CompoundBatch),
                Action::Open(..)
                | Action::Source(..)
                | Action::Start(..)
                | Action::Close
                | Action::Drop(..)
                | Action::Add(_)
                | Action::Remove(..)
                | Action::Clear
                | Action::IncludeUnlabeled(..)
                | Action::Page(..)
                | Action::Preview
                | Action::Back
                | Action::ChooseParent
                | Action::OpenFolder
                | Action::Save => None,
            }
        }
        Message::QcExport(_)
        | Message::CifImport(_)
        | Message::FramesImport(_)
        | Message::ProfileAnimation(_) => None,
        #[cfg(not(target_arch = "wasm32"))]
        Message::GifExport(action) => {
            use super::gif_export::{Action, model_panel};
            match action {
                #[cfg(any(
                    windows,
                    target_os = "linux",
                    all(test, feature = "xtb", target_os = "macos")
                ))]
                Action::Mp4Available(..) => Some(Completion::GifExport),
                Action::Picked(..)
                | Action::Finished(..)
                | Action::CloseTimeout(..)
                | Action::Model(model_panel::Action::Frame(..)) => Some(Completion::GifExport),
                Action::OpenIrc
                | Action::OpenMode
                | Action::OpenProfile
                | Action::OpenModel
                | Action::Model(
                    model_panel::Action::Movement(..)
                    | model_panel::Action::Seconds(..)
                    | model_panel::Action::Looped(..)
                    | model_panel::Action::Play
                    | model_panel::Action::Tick(..),
                )
                | Action::Replace
                | Action::OpenOrbitals
                | Action::Separate(_)
                | Action::Spin(_)
                | Action::Speed(_)
                | Action::OpenPath(_)
                | Action::Background(_)
                | Action::Turntable(_)
                | Action::Orbital(_)
                | Action::Format(_)
                | Action::Size(_)
                | Action::Fps(_)
                | Action::Transparent(_)
                | Action::Plot(_)
                | Action::Save
                | Action::Progress
                | Action::Cancel => None,
            }
        }
        Message::Xtb(action) => {
            use super::xtb::Action;
            match action {
                Action::Event(..) => Some(Completion::Xtb),
                #[cfg(not(target_arch = "wasm32"))]
                Action::Search(..) => Some(Completion::Xtb),
                Action::Esp(super::xtb::esp::Action::Done(..)) => Some(Completion::Xtb),
                #[cfg(not(target_arch = "wasm32"))]
                Action::Esp(super::xtb::esp::Action::Progress(..)) => Some(Completion::Xtb),
                #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
                Action::TsEvent(..)
                | Action::Ts(super::xtb::ts::Action::Walsh(
                    super::xtb::ts::walsh::Action::Done(..)
                    | super::xtb::ts::walsh::Action::Progress(..),
                ))
                | Action::Ts(super::xtb::ts::Action::Scheme(
                    super::xtb::ts::scheme::Action::Event(_),
                ))
                | Action::Ts(super::xtb::ts::Action::Scan(
                    super::xtb::ts::wh::Action::Progress(..) | super::xtb::ts::wh::Action::Done(..),
                )) => Some(Completion::Xtb),
                Action::Ts(super::xtb::ts::Action::Scheme(
                    super::xtb::ts::scheme::Action::Next(_),
                )) => Some(Completion::Mapping),
                Action::Ts(super::xtb::ts::Action::ReviewSheet(
                    super::xtb::ts::review::Action::Ready(..)
                    | super::xtb::ts::review::Action::Remapped(..),
                )) => Some(Completion::Mapping),
                Action::Page(..)
                | Action::Task(..)
                | Action::Charge(..)
                | Action::Unpaired(..)
                | Action::Solvent(..)
                | Action::Level(..)
                | Action::HoldFixed(..)
                | Action::Tight(..)
                | Action::Threads(..)
                | Action::Advanced
                | Action::Setup(..)
                | Action::Method(..)
                | Action::Accuracy(..)
                | Action::Temperature(..)
                | Action::Iterations(..)
                | Action::Xtb68(..)
                | Action::Run
                | Action::Entry(..)
                | Action::Retry
                | Action::RunAgain
                | Action::ResetRetry
                | Action::RetryScf(..)
                | Action::CopyDetails
                | Action::Cancel
                | Action::ApplyAnyway
                | Action::Discard => None,
                #[cfg(not(target_arch = "wasm32"))]
                Action::Palette(super::xtb::palette::Action::LighterCopyConflict(..)) => {
                    Some(Completion::Xtb)
                }
                Action::Palette(
                    super::xtb::palette::Action::Exported(..)
                    | super::xtb::palette::Action::LighterCopySaved(..)
                    | super::xtb::palette::Action::IrcExported(..)
                    | super::xtb::palette::Action::IrExported(..)
                    | super::xtb::palette::Action::UvExported(..),
                ) => Some(Completion::Xtb),
                // Path orbital work finishes in the drawing that asked for it.
                Action::Ts(super::xtb::ts::Action::OrbitalDiagram(
                    super::xtb::ts::orbital_diagram::Action::Surface(..)
                    | super::xtb::ts::orbital_diagram::Action::Pictures(..)
                    | super::xtb::ts::orbital_diagram::Action::Labels(..)
                    | super::xtb::ts::orbital_diagram::Action::Settle,
                )) => Some(Completion::Xtb),
                Action::Conformers(..) | Action::Esp(..) | Action::Palette(..) | Action::Ts(..) => {
                    None
                }
                Action::Vibrations(super::xtb::VibrationsAction::CaptionCopied(..)) => {
                    Some(Completion::Clipboard)
                }
                Action::Orbitals(
                    super::xtb::orbitals::Action::Computed(..)
                    | super::xtb::orbitals::Action::Built(..)
                    | super::xtb::orbitals::Action::Localizing(..),
                ) => Some(Completion::Xtb),
                Action::Orbitals(..) => None,
                #[cfg(not(target_arch = "wasm32"))]
                Action::Vibrations(super::xtb::VibrationsAction::Recomputed(..)) => {
                    Some(Completion::Xtb)
                }
                Action::Vibrations(..) | Action::MlipModel(..) | Action::MlipElectronic(..) => None,
                // Like path orbitals, pictures finish in the drawing that asked.
                Action::UvVis(
                    super::xtb::uv_vis::Action::Copied(..)
                    | super::xtb::uv_vis::Action::FileChosen(..)
                    | super::xtb::uv_vis::Action::Surface(..)
                    | super::xtb::uv_vis::Action::Drawn(..),
                ) => Some(Completion::Xtb),
                Action::UvVis(..) => None,
            }
        }
        Message::FigureExported(..) => Some(Completion::FigureExport),
        Message::FileFeedback(super::files::feedback::Action::ExportWriteFailed(_, export)) => {
            Some(
                if matches!(export.kind, super::figure_export::Kind::Figure) {
                    Completion::FigureExport
                } else {
                    Completion::Export
                },
            )
        }
        #[cfg(feature = "desktop-lite")]
        Message::FileFeedback(super::files::feedback::Action::FullOpened(..)) => {
            Some(Completion::FullOpened)
        }
        Message::ExportReady(export) | Message::SaveExport(_, export) => Some(match export.kind {
            super::figure_export::Kind::Figure => Completion::FigureExport,
            super::figure_export::Kind::Structure => Completion::Export,
            super::figure_export::Kind::Nmr => Completion::Nmr,
            super::figure_export::Kind::Xtb
            | super::figure_export::Kind::Irc
            | super::figure_export::Kind::Ir
            | super::figure_export::Kind::Uv => Completion::Xtb,
        }),
        // Tab wraps a routed message; its inner message is classified where it is delivered.
        Message::Tab(..) => None,
        // Handled in App::update before tab routing and every gate.
        #[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
        Message::GitHub(..) => None,
        #[cfg(not(target_arch = "wasm32"))]
        Message::Disk(..) => None,
        #[cfg(target_os = "linux")]
        Message::LinuxClipboardWindow(_) => None,
        // Controls, view/window lifecycle and sub-enums without completion variants.
        Message::ContextMenu(..)
        | Message::ModifiersChanged(..)
        | Message::WindowSize(..)
        | Message::Star(..)
        | Message::Phone(..)
        | Message::CopyFrame(..)
        | Message::StyleMenu(..)
        | Message::ColorStudio(..)
        | Message::ObjectToolbar(..)
        | Message::NumericTransform(..)
        | Message::DepthAppearance(..)
        | Message::InlineText(..)
        | Message::AtomText(..)
        | Message::Join(..)
        | Message::KeyboardDrawing(..)
        | Message::Pages(..)
        | Message::Escape
        | Message::CancelEngine(..)
        | Message::Palette(..)
        | Message::ContextKey(..)
        | Message::Shortcut(..)
        | Message::AromaticDisplay
        | Message::MakeIonic
        | Message::CenterRingCharge
        | Message::Abbreviations(..)
        | Message::TemplateNavigate(..)
        | Message::EquipmentAuthoring(..)
        | Message::Equipment(..)
        | Message::Icons(..)
        | Message::InspectorScroll(..)
        | Message::ResetBondDrawing
        | Message::FixedLength(..)
        | Message::FixedAngles(..)
        | Message::DrawingLength(..)
        | Message::ChainAtoms(..)
        | Message::ChainAngle(..)
        | Message::ApplyBondPreset(..)
        | Message::SetBondDative(_)
        | Message::BondPosition(..)
        | Message::BondColor(..)
        | Message::ApplyBondColor
        | Message::Arc(..)
        | Message::Graphics(..)
        | Message::Tlc(..)
        | Message::IrFigure(..)
        | Message::Figure(..)
        | Message::Cycle(..)
        | Message::Table(..)
        | Message::RemoveMark(..)
        | Message::RotateMark(..)
        | Message::AtomRadical(..)
        | Message::AtomSinglet(..)
        | Message::ToggleInspector
        | Message::Inspector(..)
        | Message::ReactionBondHover(..)
        | Message::InsertInput
        | Message::ToggleHelp
        | Message::Help(..)
        | Message::Commands(..)
        | Message::OpenShortcutExamples
        | Message::OpenScanExample(_)
        | Message::Viewport(..)
        | Message::ResizeInspector(..)
        | Message::CanvasInput(..)
        | Message::Canvas(..)
        | Message::Tool(..)
        | Message::MsLabelThreshold(..)
        | Message::Element(..)
        | Message::CaptionAction(..)
        | Message::TextStyle(..)
        | Message::FormatChemicalName
        | Message::AddCallout
        | Message::ToggleProperty(..)
        | Message::ShowMasses(..)
        | Message::NumberCompound(..)
        | Message::CompoundLabels(..)
        | Message::RenumberCompounds
        | Message::PropertyPlaces(..)
        | Message::FontSize(..)
        | Message::ApplyFontSize
        | Message::ColorScope(..)
        | Message::ClearRingFill
        | Message::RingEffect(..)
        | Message::HighlightStyle(..)
        | Message::ClearHighlights
        | Message::TextColor(..)
        | Message::ApplyTextColor
        | Message::TextAlign(..)
        | Message::LabelAlign(..)
        | Message::TextSpacing(..)
        | Message::TextWidth(..)
        | Message::ApplyTextWidth
        | Message::TextBackground(..)
        | Message::Import
        | Message::Example(..)
        | Message::Cleanup(..)
        | Message::Analyze
        | Message::Stereo(..)
        | Message::Undo
        | Message::Redo
        | Message::Delete
        | Message::SelectAll
        | Message::InvertSelection
        | Message::Group
        | Message::Ungroup
        | Message::IntegralGroup(..)
        | Message::AddFrame(..)
        | Message::BracketIon
        | Message::DrawChargeSeparated(_)
        | Message::NormalizeDepiction
        | Message::StatusStyle(..)
        | Message::View(..)
        | Message::Appearance(..)
        | Message::CanvasTheme(..)
        | Message::ColorTheme(..)
        | Message::QuickDrawingStyle(..)
        | Message::ThemeGenerator(..)
        | Message::Fit
        | Message::Zoom(..)
        | Message::New
        | Message::Open
        | Message::Save
        | Message::Export(..)
        | Message::ExportAgain
        | Message::ExportFigure(..)
        | Message::ExportSelectionFigure(..)
        | Message::CopySmiles
        | Message::CopyAnalysis
        | Message::CopyChemicalText
        | Message::Copy(..)
        | Message::CopyImage
        | Message::CopyForOffice
        | Message::CopyImageOn(..)
        | Message::CopyAs(..)
        | Message::Paste
        | Message::PastePicture
        | Message::Duplicate
        | Message::Transform(..)
        | Message::Arrange(..)
        | Message::ReverseBonds
        | Message::Purpose(..)
        | Message::BondDepth(..)
        | Message::RingSize(..)
        | Message::AromaticRing(..)
        | Message::ToggleAromaticRing
        | Message::ToggleSelectedRing
        | Message::ArrowStyle(..)
        | Message::ArrowAction(..)
        | Message::ArrowLabelGap(..)
        | Message::CustomElement(..)
        | Message::ApplyElement
        | Message::InsertTemplate(..)
        | Message::SaveAs
        | Message::SaveFormat(..)
        | Message::KeepFormat
        | Message::Tick
        | Message::Restore
        | Message::DismissRecovery
        | Message::FileFeedback(..)
        | Message::Charge(..)
        | Message::Isotope(..)
        | Message::ApplyIsotope
        | Message::SetIsotope(..)
        | Message::Tabs(..)
        | Message::Close(..)
        | Message::Discard
        | Message::Cancel
        | Message::Prompt(_) => None,
        Message::DownloadName(_) => None,
    }
}

#[cfg(test)]
mod tests;
