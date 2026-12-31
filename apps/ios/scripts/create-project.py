#!/usr/bin/env python3
"""Generate the checked-in Xcode project without third-party build generators."""
import os
from hashlib import sha256
from pathlib import Path

root = Path(__file__).resolve().parent.parent
# The Apple team stays out of the checked-in project; supply it through the
# environment or as the first argument when generating a signing build.
team = (os.environ.get("MIAO_DEVELOPMENT_TEAM") or (os.sys.argv[1] if len(os.sys.argv) > 1 else "")).strip()
team_settings = f' DEVELOPMENT_TEAM = "{team}";' if team else ""
entries = []
def ident(name):
    return sha256(name.encode()).hexdigest()[:24].upper()
def add(name, body):
    entries.append(f'\t\t{ident(name)} = {{ {body} }};')
def refs(names):
    return '(' + ', '.join(ident(name) for name in names) + ',)'
files = sorted(path.name for path in (root / 'Miao').glob('*.swift'))
for name in files:
    add('file:' + name, f'isa = PBXFileReference; lastKnownFileType = sourcecode.swift; path = "{name}"; sourceTree = "<group>";')
    add('build:' + name, f'isa = PBXBuildFile; fileRef = {ident("file:" + name)};')
add('assets-file', 'isa = PBXFileReference; lastKnownFileType = folder.assetcatalog; path = Assets.xcassets; sourceTree = "<group>";')
add('assets-build', f'isa = PBXBuildFile; fileRef = {ident("assets-file")};')
add('icon-license-file', 'isa = PBXFileReference; lastKnownFileType = text; path = "Icon-LICENSE.txt"; sourceTree = "<group>";')
add('icon-license-build', f'isa = PBXBuildFile; fileRef = {ident("icon-license-file")};')
add('localizable-file', 'isa = PBXFileReference; lastKnownFileType = text.json.xcstrings; path = "Localizable.xcstrings"; sourceTree = "<group>";')
add('localizable-build', f'isa = PBXBuildFile; fileRef = {ident("localizable-file")};')
add('app', 'isa = PBXFileReference; explicitFileType = wrapper.application; includeInIndex = 0; path = Miao.app; sourceTree = BUILT_PRODUCTS_DIR;')
add('source-group', f'isa = PBXGroup; children = {refs(["file:" + name for name in files] + ["assets-file", "icon-license-file", "localizable-file"])}; path = Miao; sourceTree = "<group>";')
widget_files = sorted(path.name for path in (root / 'MiaoLiveActivity').glob('*.swift'))
for name in widget_files:
    add('widget-file:' + name, f'isa = PBXFileReference; lastKnownFileType = sourcecode.swift; path = "{name}"; sourceTree = "<group>";')
    add('widget-build:' + name, f'isa = PBXBuildFile; fileRef = {ident("widget-file:" + name)};')
add('widget-shared-build:MiaoTurnAttributes.swift', f'isa = PBXBuildFile; fileRef = {ident("file:MiaoTurnAttributes.swift")};')
add('widget-info-file', 'isa = PBXFileReference; lastKnownFileType = text.plist.xml; path = "Info.plist"; sourceTree = "<group>";')
add('widget-group', f'isa = PBXGroup; children = {refs(["widget-file:" + name for name in widget_files] + ["widget-info-file"])}; path = MiaoLiveActivity; sourceTree = "<group>";')
add('widget-product', 'isa = PBXFileReference; explicitFileType = "wrapper.app-extension"; includeInIndex = 0; path = MiaoLiveActivity.appex; sourceTree = BUILT_PRODUCTS_DIR;')
add('widget-sources', f'isa = PBXSourcesBuildPhase; buildActionMask = 2147483647; files = {refs(["widget-build:" + name for name in widget_files] + ["widget-shared-build:MiaoTurnAttributes.swift"])}; runOnlyForDeploymentPostprocessing = 0;')
add('widget-frameworks', 'isa = PBXFrameworksBuildPhase; buildActionMask = 2147483647; files = (); runOnlyForDeploymentPostprocessing = 0;')
add('widget-resources', 'isa = PBXResourcesBuildPhase; buildActionMask = 2147483647; files = (); runOnlyForDeploymentPostprocessing = 0;')
add('widget-embed-build', f'isa = PBXBuildFile; fileRef = {ident("widget-product")}; settings = {{ ATTRIBUTES = (RemoveHeadersOnCopy, ); }};')
add('embed-extensions', f'isa = PBXCopyFilesBuildPhase; buildActionMask = 2147483647; dstPath = ""; dstSubfolderSpec = 13; files = {refs(["widget-embed-build"])}; name = "Embed Foundation Extensions"; runOnlyForDeploymentPostprocessing = 0;')
add('widget-proxy', f'isa = PBXContainerItemProxy; containerPortal = {ident("project")}; proxyType = 1; remoteGlobalIDString = {ident("widget-target")}; remoteInfo = MiaoLiveActivity;')
add('widget-dependency', f'isa = PBXTargetDependency; target = {ident("widget-target")}; targetProxy = {ident("widget-proxy")};')
add('products', f'isa = PBXGroup; children = {refs(["app", "widget-product", "ui-product"])}; name = Products; sourceTree = "<group>";')
add('ui-file', 'isa = PBXFileReference; lastKnownFileType = sourcecode.swift; path = PairingUITests.swift; sourceTree = "<group>";')
add('ui-build', f'isa = PBXBuildFile; fileRef = {ident("ui-file")};')
add('ui-group', f'isa = PBXGroup; children = {refs(["ui-file"])}; path = MiaoUITests; sourceTree = "<group>";')
add('ui-product', 'isa = PBXFileReference; explicitFileType = wrapper.cfbundle; includeInIndex = 0; path = MiaoUITests.xctest; sourceTree = BUILT_PRODUCTS_DIR;')
add('ui-sources', f'isa = PBXSourcesBuildPhase; buildActionMask = 2147483647; files = {refs(["ui-build"])}; runOnlyForDeploymentPostprocessing = 0;')
add('ui-proxy', f'isa = PBXContainerItemProxy; containerPortal = {ident("project")}; proxyType = 1; remoteGlobalIDString = {ident("target")}; remoteInfo = Miao;')
add('ui-dependency', f'isa = PBXTargetDependency; target = {ident("target")}; targetProxy = {ident("ui-proxy")};')
add('main-group', f'isa = PBXGroup; children = {refs(["source-group", "widget-group", "ui-group", "products"])}; sourceTree = "<group>";')
add('package', 'isa = XCLocalSwiftPackageReference; relativePath = MiaoCore;')
add('product', f'isa = XCSwiftPackageProductDependency; package = {ident("package")}; productName = MiaoCore;')
add('framework-build', f'isa = PBXBuildFile; productRef = {ident("product")};')
# Remote SwiftPM dependencies. Pinned to a branch so the checked-in project
# resolves without guessing tags; bump deliberately when a package moves.
# Keep this list small: every entry slows the cold build of the app. ExyteChat
# was evaluated and dropped: it drags GiphyUISDK, ExyteMediaPicker, Kingfisher
# and libwebp into a text-only agent conversation.
remote = [
    ("markdown", "https://github.com/swiftlang/swift-markdown.git", "main", ["Markdown"]),
    # Textual needs iOS 18; MarkdownUI keeps the app's iOS 17 floor.
    ("markdownui", "https://github.com/gonzalezreal/swift-markdown-ui.git", "main", ["MarkdownUI"]),
    ("swiftmath", "https://github.com/mgriebling/SwiftMath.git", "main", ["SwiftMath"]),
    ("highlightr", "https://github.com/raspu/Highlightr.git", "master", ["Highlightr"]),
    ("mcp", "https://github.com/modelcontextprotocol/swift-sdk.git", "main", ["MCP"]),
]
remote_products = []
for slug, url, branch, products in remote:
    add(f'pkg-{slug}', f'isa = XCRemoteSwiftPackageReference; repositoryURL = "{url}"; requirement = {{ kind = branch; branch = {branch}; }};')
    for product in products:
        add(f'prod-{product}', f'isa = XCSwiftPackageProductDependency; package = {ident(f"pkg-{slug}")}; productName = {product};')
        add(f'fb-{product}', f'isa = PBXBuildFile; productRef = {ident(f"prod-{product}")};')
        remote_products.append(f'prod-{product}')
add('sources', f'isa = PBXSourcesBuildPhase; buildActionMask = 2147483647; files = {refs(["build:" + name for name in files])}; runOnlyForDeploymentPostprocessing = 0;')
add('frameworks', f'isa = PBXFrameworksBuildPhase; buildActionMask = 2147483647; files = {refs(["framework-build"] + ["fb-" + product for _, _, _, products in remote for product in products])}; runOnlyForDeploymentPostprocessing = 0;')
add('resources', f'isa = PBXResourcesBuildPhase; buildActionMask = 2147483647; files = {refs(["assets-build", "icon-license-build", "localizable-build"])}; runOnlyForDeploymentPostprocessing = 0;')
for config in ['Debug', 'Release']:
    common = 'CLANG_ENABLE_MODULES = YES; IPHONEOS_DEPLOYMENT_TARGET = 17.0; SDKROOT = iphoneos;'
    if config == 'Debug':
        common += ' ONLY_ACTIVE_ARCH = YES; DEBUG_INFORMATION_FORMAT = dwarf; GCC_OPTIMIZATION_LEVEL = 0; SWIFT_OPTIMIZATION_LEVEL = "-Onone"; SWIFT_ACTIVE_COMPILATION_CONDITIONS = DEBUG;'
    else:
        common += ' DEBUG_INFORMATION_FORMAT = "dwarf-with-dsym"; SWIFT_OPTIMIZATION_LEVEL = "-O";'
    add('project:' + config, f'isa = XCBuildConfiguration; buildSettings = {{ {common} }}; name = {config};')
    target = '''ASSETCATALOG_COMPILER_APPICON_NAME = AppIcon; CODE_SIGN_ENTITLEMENTS = Miao/Miao.entitlements; CODE_SIGN_STYLE = Automatic; CURRENT_PROJECT_VERSION = 1; GENERATE_INFOPLIST_FILE = NO;
        INFOPLIST_FILE = Miao/Info.plist; MARKETING_VERSION = "$(MIAO_VERSION)"; MIAO_PUSH_ENVIRONMENT = disabled; MIAO_HUB_ORIGIN = "";
        PRODUCT_BUNDLE_IDENTIFIER = dev.miao.remote; PRODUCT_NAME = Miao;
        SUPPORTED_PLATFORMS = "iphoneos iphonesimulator"; SWIFT_VERSION = 5.0;
        SWIFT_STRICT_CONCURRENCY = complete; TARGETED_DEVICE_FAMILY = "1,2";''' + team_settings + '''
        LD_RUNPATH_SEARCH_PATHS = "$(inherited) @executable_path/Frameworks";'''
    add('target:' + config, f'isa = XCBuildConfiguration; buildSettings = {{ {target} }}; name = {config};')
    widget = '''APPLICATION_EXTENSION_API_ONLY = YES; CODE_SIGN_STYLE = Automatic; CURRENT_PROJECT_VERSION = 1; GENERATE_INFOPLIST_FILE = NO;
        INFOPLIST_FILE = MiaoLiveActivity/Info.plist; MARKETING_VERSION = "$(MIAO_VERSION)";
        PRODUCT_BUNDLE_IDENTIFIER = dev.miao.remote.LiveActivity; PRODUCT_NAME = MiaoLiveActivity;
        SKIP_INSTALL = YES; SUPPORTED_PLATFORMS = "iphoneos iphonesimulator"; SWIFT_VERSION = 5.0;
        SWIFT_STRICT_CONCURRENCY = complete; TARGETED_DEVICE_FAMILY = "1,2";''' + team_settings + '''
        LD_RUNPATH_SEARCH_PATHS = "$(inherited) @executable_path/Frameworks @executable_path/../../Frameworks";'''
    add('widget:' + config, f'isa = XCBuildConfiguration; buildSettings = {{ {widget} }}; name = {config};')
    ui = 'CODE_SIGN_STYLE = Automatic; GENERATE_INFOPLIST_FILE = YES; PRODUCT_BUNDLE_IDENTIFIER = dev.miao.remote.uitests; PRODUCT_NAME = MiaoUITests; SWIFT_VERSION = 5.0; TARGETED_DEVICE_FAMILY = "1,2"; TEST_TARGET_NAME = Miao;' + team_settings
    add('ui:' + config, f'isa = XCBuildConfiguration; buildSettings = {{ {ui} }}; name = {config};')
for kind in ['project', 'target', 'widget', 'ui']:
    add(kind + '-configs', f'isa = XCConfigurationList; buildConfigurations = {refs([kind + ":Debug", kind + ":Release"])}; defaultConfigurationIsVisible = 0; defaultConfigurationName = Release;')
add('target', f'''isa = PBXNativeTarget; buildConfigurationList = {ident("target-configs")};
    buildPhases = {refs(["sources", "frameworks", "resources", "embed-extensions"])}; buildRules = (); dependencies = {refs(["widget-dependency"])};
    name = Miao; packageProductDependencies = {refs(["product"] + remote_products)}; productName = Miao;
    productReference = {ident("app")}; productType = "com.apple.product-type.application";''')
add('widget-target', f'''isa = PBXNativeTarget; buildConfigurationList = {ident("widget-configs")};
    buildPhases = {refs(["widget-sources", "widget-frameworks", "widget-resources"])}; buildRules = (); dependencies = ();
    name = MiaoLiveActivity; productName = MiaoLiveActivity;
    productReference = {ident("widget-product")}; productType = "com.apple.product-type.app-extension";''')
add('ui-target', f'''isa = PBXNativeTarget; buildConfigurationList = {ident("ui-configs")}; buildPhases = {refs(["ui-sources"])}; buildRules = (); dependencies = {refs(["ui-dependency"])}; name = MiaoUITests; productName = MiaoUITests; productReference = {ident("ui-product")}; productType = "com.apple.product-type.bundle.ui-testing";''')
add('project', f'''isa = PBXProject; attributes = {{ BuildIndependentTargetsInParallel = YES; LastUpgradeCheck = 1500; }};
    buildConfigurationList = {ident("project-configs")}; compatibilityVersion = "Xcode 14.0";
    developmentRegion = "zh-Hans"; hasScannedForEncodings = 0; knownRegions = (en, Base, "zh-Hans");
    mainGroup = {ident("main-group")}; packageReferences = {refs(["package"] + ["pkg-" + slug for slug, _, _, _ in remote])};
    productRefGroup = {ident("products")}; projectDirPath = ""; projectRoot = ""; targets = {refs(["target", "widget-target", "ui-target"])};''')
(root / 'Miao.xcodeproj/project.pbxproj').write_text('// !$*UTF8*$!\n{\n\tarchiveVersion = 1;\n\tclasses = {};\n\tobjectVersion = 56;\n\tobjects = {\n' + '\n'.join(entries) + '\n\t};\n\trootObject = ' + ident('project') + ';\n}\n', encoding='utf-8', newline='\n')
(root / 'Miao.xcodeproj/xcshareddata/xcschemes/Miao.xcscheme').write_text(f'''<?xml version="1.0" encoding="UTF-8"?>
<Scheme LastUpgradeVersion="1500" version="1.3">
  <BuildAction parallelizeBuildables="YES" buildImplicitDependencies="YES"><BuildActionEntries><BuildActionEntry buildForTesting="YES" buildForRunning="YES" buildForProfiling="YES" buildForArchiving="YES" buildForAnalyzing="YES"><BuildableReference BuildableIdentifier="primary" BlueprintIdentifier="{ident('target')}" BuildableName="Miao.app" BlueprintName="Miao" ReferencedContainer="container:Miao.xcodeproj"/></BuildActionEntry></BuildActionEntries></BuildAction>
  <TestAction buildConfiguration="Debug" selectedDebuggerIdentifier="Xcode.DebuggerFoundation.Debugger.LLDB" selectedLauncherIdentifier="Xcode.IDEFoundation.Launcher.LLDB" shouldUseLaunchSchemeArgsEnv="NO"><Testables><TestableReference skipped="NO"><BuildableReference BuildableIdentifier="primary" BlueprintIdentifier="{ident('ui-target')}" BuildableName="MiaoUITests.xctest" BlueprintName="MiaoUITests" ReferencedContainer="container:Miao.xcodeproj"/></TestableReference></Testables><MacroExpansion><BuildableReference BuildableIdentifier="primary" BlueprintIdentifier="{ident('target')}" BuildableName="Miao.app" BlueprintName="Miao" ReferencedContainer="container:Miao.xcodeproj"/></MacroExpansion><EnvironmentVariables><EnvironmentVariable key="MIAO_UI_TEST_FIXTURE" value="$(MIAO_UI_TEST_FIXTURE)" isEnabled="YES"/></EnvironmentVariables></TestAction>
  <LaunchAction buildConfiguration="Debug" selectedDebuggerIdentifier="Xcode.DebuggerFoundation.Debugger.LLDB" selectedLauncherIdentifier="Xcode.IDEFoundation.Launcher.LLDB" launchStyle="0" useCustomWorkingDirectory="NO" ignoresPersistentStateOnLaunch="NO" debugServiceExtension="internal" allowLocationSimulation="YES"><BuildableProductRunnable runnableDebuggingMode="0"><BuildableReference BuildableIdentifier="primary" BlueprintIdentifier="{ident('target')}" BuildableName="Miao.app" BlueprintName="Miao" ReferencedContainer="container:Miao.xcodeproj"/></BuildableProductRunnable></LaunchAction>
  <ProfileAction buildConfiguration="Release" shouldUseLaunchSchemeArgsEnv="YES" savedToolIdentifier="" useCustomWorkingDirectory="NO" debugServiceExtension="internal"><BuildableProductRunnable runnableDebuggingMode="0"><BuildableReference BuildableIdentifier="primary" BlueprintIdentifier="{ident('target')}" BuildableName="Miao.app" BlueprintName="Miao" ReferencedContainer="container:Miao.xcodeproj"/></BuildableProductRunnable></ProfileAction>
  <AnalyzeAction buildConfiguration="Debug"/><ArchiveAction buildConfiguration="Release" revealArchiveInOrganizer="YES"/>
</Scheme>
''', encoding='utf-8', newline='\n')
